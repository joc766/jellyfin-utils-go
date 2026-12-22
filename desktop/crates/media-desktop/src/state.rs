use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use media_client::{
    Client, DEFAULT_SERVER, Detail, FileCopy, Job, JobAction, JobPage, Kind, MissingCopies, Result,
    Side, Title, TitleFile, Tree,
};
use rune::{Pixels, TextEdit, Tx, Waker};
use tokio::runtime::Runtime;
use tokio::task::JoinHandle;

use crate::player::Preview;
use crate::posters::Posters;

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
    Missing(u64, Result<HashMap<String, MissingCopies>>),
    Detail(u64, Result<Detail>),
    Jobs(u64, Result<JobPage>),
    JobChange(Result<()>, Result<JobPage>),
    Poster(u64, String, Option<Pixels>),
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
    pub tree: Tree,
    pub query: TextEdit,
    pub folder: Option<String>,
    pub titles: Load<Vec<Title>>,
    pub local_only: bool,
    pub missing: Load<HashMap<String, MissingCopies>>,
    pub posters: Posters,
    pub detail: Load<Detail>,
    pub jobs: Load<JobPage>,
    pub queue_busy: bool,
    pub queue_error: Option<String>,
    pub confirm_cancel: Option<u64>,
    pub history: Load<JobPage>,
    pub preview: Option<Preview>,
    pub position: u8,
    client: Option<Client>,
    runtime: Option<Runtime>,
    send: Sender<Update>,
    receive: Receiver<Update>,
    waker: Option<Waker>,
    title_request: Option<JoinHandle<()>>,
    missing_request: Option<JoinHandle<()>>,
    detail_request: Option<JoinHandle<()>>,
    title_generation: u64,
    detail_generation: u64,
    job_generation: u64,
    job_request: Option<JoinHandle<()>>,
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
            tree: Tree::Compressed,
            query: TextEdit::new(""),
            folder: None,
            titles: Load::default(),
            local_only: false,
            missing: Load::default(),
            posters: Posters::default(),
            detail: Load::default(),
            jobs: Load::default(),
            queue_busy: false,
            queue_error: None,
            confirm_cancel: None,
            history: Load::default(),
            preview: None,
            position: 10,
            client: None,
            runtime: None,
            send,
            receive,
            waker: None,
            title_request: None,
            missing_request: None,
            detail_request: None,
            title_generation: 0,
            detail_generation: 0,
            job_generation: 0,
            job_request: None,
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
        if let Some(request) = self.missing_request.take() {
            request.abort();
        }
        if self.local_only && side == Side::Local {
            self.missing_request = self.spawn_request(move |client| async move {
                Update::Missing(generation, client.local_only(kind).await)
            });
            if self.missing_request.is_some() {
                self.missing.start();
            }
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
        self.missing = Load::default();
        self.posters.reset();
        self.refresh_library();
    }

    pub fn toggle_local_only(&mut self) {
        self.local_only = !self.local_only;
        self.missing = Load::default();
        self.select_title(None);
        self.refresh_library();
    }

    pub fn browse_tree(&mut self, tree: Tree) {
        if tree == self.tree {
            return;
        }
        self.tree = tree;
        self.preview = None;
        if self.folder.as_ref().is_some_and(|folder| {
            !self
                .titles
                .value
                .iter()
                .flatten()
                .any(|title| &title.folder == folder && title.has_tree(tree))
        }) {
            self.select_title(None);
        }
    }

    pub fn reload_library(&mut self) {
        self.posters.reset();
        self.refresh_library();
    }

    fn load_posters(&mut self) {
        if let (Some(runtime), Some(client), Some(titles), Some(waker)) =
            (&self.runtime, &self.client, &self.titles.value, &self.waker)
        {
            let send = self.send.clone();
            let waker = waker.clone();
            self.posters.load(
                runtime,
                client.clone(),
                self.side,
                titles,
                move |generation, folder, pixels| {
                    if send
                        .send(Update::Poster(generation, folder, pixels))
                        .is_ok()
                    {
                        waker();
                    }
                },
            );
        }
    }

    pub fn refresh_jobs(&mut self) {
        if self.jobs.pending || self.queue_busy {
            return;
        }
        self.next_jobs = Instant::now() + Duration::from_secs(4);
        let generation = self.job_generation;
        self.job_request = self.spawn_request(move |client| async move {
            Update::Jobs(generation, client.jobs().await)
        });
        if self.job_request.is_some() {
            self.jobs.start();
        }
    }

    pub fn queue_action(&mut self, action: JobAction) {
        if self.queue_busy || self.jobs.error.is_some() {
            return;
        }
        if self
            .spawn_request(move |client| async move {
                let result = client.job_action(&action).await;
                Update::JobChange(result, client.jobs().await)
            })
            .is_some()
        {
            self.queue_busy = true;
            self.queue_error = None;
            self.confirm_cancel = None;
            self.job_generation += 1;
            if let Some(task) = self.job_request.take() {
                task.abort();
            }
            self.jobs.pending = false;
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
                    let loaded = result.is_ok();
                    self.titles.finish(result);
                    if loaded {
                        self.load_posters();
                    }
                }
                Update::Detail(generation, result) if generation == self.detail_generation => {
                    self.detail.finish(result)
                }
                Update::Missing(generation, result) if generation == self.title_generation => {
                    self.missing.finish(result);
                }
                Update::Jobs(generation, result) if generation == self.job_generation => {
                    self.jobs.finish(result);
                    self.watch_active();
                }
                Update::JobChange(result, snapshot) => {
                    self.queue_busy = false;
                    self.queue_error = result.err();
                    self.jobs.finish(snapshot);
                    self.next_jobs = Instant::now() + Duration::from_secs(4);
                    self.watch_active();
                }
                Update::Poster(generation, folder, pixels) => {
                    self.posters.accept(generation, folder, pixels)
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
            if Instant::now() >= self.next_jobs && !self.jobs.pending && !self.queue_busy {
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
                ..Title::default()
            },
            Title {
                folder: "Another Movie (2010)".into(),
                raw: false,
                compressed: true,
                ..Title::default()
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
                can_pause: true,
                cleaning_up: false,
                transfer_phase: None,
            }],
            next_before_id: None,
        });
    }
}
