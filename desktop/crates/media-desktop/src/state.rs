use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use media_client::{
    Client, DEFAULT_SERVER, Detail, FileCopy, Job, JobPage, Kind, Result, Side, Title, TitleFile,
    Tree,
};
use rune::{TextEdit, Tx, Waker};
use tokio::runtime::Runtime;
use tokio::task::JoinHandle;

use crate::player::Preview;

pub struct Load<T> {
    pub value: Option<T>,
    pub error: Option<String>,
    pub pending: bool,
}

impl<T> Default for Load<T> {
    fn default() -> Self {
        Self {
            value: None,
            error: None,
            pending: false,
        }
    }
}

impl<T> Load<T> {
    fn start(&mut self) {
        self.pending = true;
        self.error = None;
    }

    fn finish(&mut self, result: Result<T>) {
        self.pending = false;
        match result {
            Ok(value) => self.value = Some(value),
            Err(error) => self.error = Some(error),
        }
    }
}

enum Update {
    Titles(u64, Result<Vec<Title>>),
    Detail(u64, Result<Detail>),
    Jobs(Result<JobPage>),
    History(Result<JobPage>),
    Progress(Job),
    StreamClosed(u64),
}

pub struct State {
    pub server: String,
    pub offline: bool,
    pub connection_error: Option<String>,
    pub queue_open: bool,
    pub history_open: bool,
    pub kind: Kind,
    pub side: Side,
    pub tree: Option<Tree>,
    pub query: TextEdit,
    pub folder: Option<String>,
    pub titles: Load<Vec<Title>>,
    pub detail: Load<Detail>,
    pub jobs: Load<JobPage>,
    pub history: Load<JobPage>,
    pub preview: Option<Preview>,
    pub position: u8,
    client: Option<Client>,
    runtime: Option<Runtime>,
    send: Sender<Update>,
    receive: Receiver<Update>,
    waker: Option<Waker>,
    title_request: Option<JoinHandle<()>>,
    detail_request: Option<JoinHandle<()>>,
    title_generation: u64,
    detail_generation: u64,
    watched: Option<(u64, JoinHandle<()>)>,
    next_jobs: Instant,
    next_library: Instant,
}

impl State {
    pub fn new() -> Self {
        let server = std::env::var("MEDIA_MANAGER_URL").unwrap_or_else(|_| DEFAULT_SERVER.into());
        let (send, receive) = mpsc::channel();
        Self {
            server,
            offline: false,
            connection_error: None,
            queue_open: false,
            history_open: false,
            kind: Kind::Movie,
            side: Side::Local,
            tree: None,
            query: TextEdit::new(""),
            folder: None,
            titles: Load::default(),
            detail: Load::default(),
            jobs: Load::default(),
            history: Load::default(),
            preview: None,
            position: 10,
            client: None,
            runtime: None,
            send,
            receive,
            waker: None,
            title_request: None,
            detail_request: None,
            title_generation: 0,
            detail_generation: 0,
            watched: None,
            next_jobs: Instant::now(),
            next_library: Instant::now(),
        }
    }

    pub fn setup(&mut self, waker: Waker) {
        self.waker = Some(waker);
        if self.offline {
            return;
        }
        match Client::new(&self.server).and_then(|client| {
            Runtime::new()
                .map(|runtime| (client, runtime))
                .map_err(|e| e.to_string())
        }) {
            Ok((client, runtime)) => {
                self.client = Some(client);
                self.runtime = Some(runtime);
                self.refresh_library();
                self.refresh_jobs();
            }
            Err(error) => self.connection_error = Some(error),
        }
    }

    fn spawn_request<F, Fut>(&self, work: F) -> Option<JoinHandle<()>>
    where
        F: FnOnce(Client) -> Fut + Send + 'static,
        Fut: Future<Output = Update> + Send + 'static,
    {
        let client = self.client.clone()?;
        let runtime = self.runtime.as_ref()?;
        let send = self.send.clone();
        let waker = self.waker.clone()?;
        Some(runtime.spawn(async move {
            if send.send(work(client).await).is_ok() {
                waker();
            }
        }))
    }

    pub fn refresh_library(&mut self) {
        self.next_library = Instant::now() + Duration::from_secs(30);
        if let Some(task) = self.title_request.take() {
            task.abort();
        }
        self.title_generation += 1;
        let generation = self.title_generation;
        let (kind, side) = (self.kind, self.side);
        self.title_request = self.spawn_request(move |client| async move {
            Update::Titles(generation, client.titles(kind, side).await)
        });
        if self.title_request.is_some() {
            self.titles.start();
        }
        self.refresh_detail();
    }

    fn refresh_detail(&mut self) {
        if let Some(task) = self.detail_request.take() {
            task.abort();
        }
        self.detail_generation += 1;
        let Some(folder) = self.folder.clone() else {
            return;
        };
        let (kind, generation) = (self.kind, self.detail_generation);
        self.detail_request = self.spawn_request(move |client| async move {
            Update::Detail(generation, client.title(kind, &folder).await)
        });
        if self.detail_request.is_some() {
            self.detail.start();
        }
    }

    pub fn select_title(&mut self, folder: Option<String>) {
        self.folder = folder;
        self.detail = Load::default();
        self.preview = None;
        self.refresh_detail();
    }

    pub fn browse(&mut self, kind: Kind, side: Side) {
        if (kind, side) == (self.kind, self.side) {
            return;
        }
        (self.kind, self.side) = (kind, side);
        self.select_title(None);
        self.titles = Load::default();
        self.refresh_library();
    }

    pub fn refresh_jobs(&mut self) {
        if self.jobs.pending {
            return;
        }
        self.next_jobs = Instant::now() + Duration::from_secs(4);
        if self
            .spawn_request(|client| async move { Update::Jobs(client.jobs().await) })
            .is_some()
        {
            self.jobs.start();
        }
    }

    pub fn load_history(&mut self, before: Option<u64>) {
        if self.history.pending {
            return;
        }
        if self
            .spawn_request(
                move |client| async move { Update::History(client.history(before).await) },
            )
            .is_some()
        {
            // Replace the page only after a successful read; retain it on failure.
            self.history.start();
        }
    }

    fn watch_active(&mut self) {
        let active = self
            .jobs
            .value
            .as_ref()
            .and_then(|page| {
                page.jobs
                    .iter()
                    .find(|job| matches!(job.status.as_str(), "running" | "pausing" | "cancelling"))
            })
            .map(|job| job.id);
        if self.watched.as_ref().map(|(id, _)| *id) == active {
            return;
        }
        if let Some((_, task)) = self.watched.take() {
            task.abort();
        }
        let Some(id) = active else { return };
        let send = self.send.clone();
        let Some(waker) = self.waker.clone() else {
            return;
        };
        if let Some(task) = self.spawn_request(move |client| async move {
            let _ = client
                .watch_job(id, |job| {
                    if send.send(Update::Progress(job)).is_ok() {
                        waker();
                    }
                })
                .await;
            Update::StreamClosed(id)
        }) {
            self.watched = Some((id, task));
        }
    }

    pub fn start_preview(&mut self, title: String, side: Side, copy: &FileCopy) {
        if let (Some(client), Some(waker)) = (&self.client, &self.waker) {
            self.preview = Some(Preview::new(
                title,
                side,
                client.media_url(side, copy).into(),
                self.position,
                waker.clone(),
            ));
        }
    }

    pub fn open_web(&self) {
        if let (Some(client), Some(runtime)) = (&self.client, &self.runtime) {
            let url = client.web_url();
            runtime.spawn_blocking(move || {
                let _ = std::process::Command::new("open").arg(url).status();
            });
        }
    }

    pub fn poll(&mut self, _: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        while let Ok(update) = self.receive.try_recv() {
            changed = true;
            match update {
                Update::Titles(generation, result) if generation == self.title_generation => {
                    self.titles.finish(result)
                }
                Update::Detail(generation, result) if generation == self.detail_generation => {
                    self.detail.finish(result)
                }
                Update::Jobs(result) => {
                    self.jobs.finish(result);
                    self.watch_active();
                }
                Update::History(result) => self.history.finish(result),
                Update::Progress(job) => {
                    let finished = job.finished;
                    if let Some(existing) = self.jobs.value.as_mut().and_then(|page| {
                        page.jobs
                            .iter_mut()
                            .find(|existing| existing.id == job.id && !existing.finished)
                    }) {
                        *existing = job;
                        if finished {
                            self.refresh_library();
                            self.refresh_jobs();
                        }
                    }
                }
                Update::StreamClosed(id)
                    if self
                        .watched
                        .as_ref()
                        .is_some_and(|(watched, _)| *watched == id) =>
                {
                    self.watched = None;
                }
                _ => {}
            }
        }
        if self.runtime.is_some() {
            if Instant::now() >= self.next_jobs && !self.jobs.pending {
                self.refresh_jobs();
                changed = true;
            }
            if Instant::now() >= self.next_library {
                self.refresh_library();
                changed = true;
            }
            tx.wake_after(Duration::from_secs(1));
        }
        if let Some(preview) = &mut self.preview {
            changed |= preview.poll(tx);
        }
        changed
    }

    pub fn fixture(&mut self, queue: bool) {
        let folder = "Example Movie (1976)".to_owned();
        self.offline = true;
        self.queue_open = queue;
        self.folder = Some(folder.clone());
        self.titles.value = Some(vec![
            Title {
                folder,
                raw: true,
                compressed: true,
            },
            Title {
                folder: "Another Movie (2010)".into(),
                raw: false,
                compressed: true,
            },
        ]);
        self.detail.value = Some(Detail {
            inventories: Vec::new(),
            files: vec![TitleFile {
                id: "compressed/example".into(),
                name: "Example Movie - CRF 18.mp4".into(),
                tree: Tree::Compressed,
                local: Some(FileCopy {
                    path: "compressed/movie/Example Movie/Example Movie - CRF 18.mp4".into(),
                    revision: "demo".into(),
                    bytes: 5_400_000_000,
                }),
                remote: None,
                source: None,
            }],
        });
        self.jobs.value = Some(JobPage {
            jobs: vec![Job {
                id: 217,
                label: "Encode · Example Movie".into(),
                status: "running".into(),
                finished: false,
                percent: 46.0,
                error: None,
                remaining_seconds: Some(75.0),
                transfer_bytes_per_second: None,
            }],
            next_before_id: None,
        });
    }
}
