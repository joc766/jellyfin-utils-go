use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;
use web_time::{Instant, SystemTime, UNIX_EPOCH};

use crate::platform::{JoinHandle, Runtime, TaskBound};
use media_client::{
    Catalog, Client, Detail, FileCopy, FileInfo, Job, JobAction, JobPage, Kind, MissingCopies,
    Movie, ReadError, ReadResult, Result, Side, Title, TitleFile, Tree,
};
use rune::{Pixels, TextEdit, Tx, Waker};
use rune_kit_core::sortable::SortableState;
use rune_kit_core::{DrawerState, SelectState};

use crate::image_cache::ImageCache;
#[cfg(not(target_arch = "wasm32"))]
use crate::player::Preview;
use crate::posters::{Posters, load_image};

#[path = "actions.rs"]
pub mod actions;
use actions::{ActionUpdate, Actions};

pub struct Load<T> {
    pub value: Option<T>,
    pub error: Option<String>,
    pub pending: bool,
    pub stale: bool,
    pub observed: Option<Instant>,
}

impl<T> Default for Load<T> {
    fn default() -> Self {
        Self {
            value: None,
            error: None,
            pending: false,
            stale: false,
            observed: None,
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
            Ok(value) => {
                self.value = Some(value);
                self.observed = Some(Instant::now());
                self.stale = false;
            }
            Err(error) => {
                self.error = Some(error);
                self.stale = true;
            }
        }
    }
}

#[derive(Default)]
struct Retry {
    attempt: u8,
    at: Option<Instant>,
    not_before: Option<Instant>,
}

impl Retry {
    fn settle(&mut self, delay: Option<Duration>, now: Instant, jitter: Duration) {
        self.at = None;
        self.not_before = delay.and_then(|delay| now.checked_add(delay));
        if let Some(delay) = delay
            && let Some(seconds) = [1, 2, 4, 8].get(self.attempt as usize)
        {
            self.at = now.checked_add(delay.max(Duration::from_secs(*seconds) + jitter));
        }
    }

    fn advance(&mut self, now: Instant) -> bool {
        if self.at.is_some_and(|at| now >= at) {
            self.at = None;
            self.attempt += 1;
            return true;
        }
        false
    }

    fn waiting(&self, now: Instant) -> bool {
        self.at.is_some() || self.not_before.is_some_and(|at| now < at)
    }
}

fn settle_retry(retry: &mut Retry, delay: Option<Duration>) {
    let jitter = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    retry.settle(
        delay,
        Instant::now(),
        Duration::from_millis(u64::from(jitter.subsec_nanos() % 250)),
    );
}

struct CachedProject {
    server: String,
    kind: Kind,
    folder: String,
    detail: Detail,
    observed: Instant,
}

#[derive(Default)]
pub struct Shelf {
    pub titles: Load<Vec<Title>>,
    pub posters: Posters,
    request: Option<JoinHandle<()>>,
    retry: Retry,
}

pub struct Project {
    pub title: Title,
    pub side: Side,
    pub raw_open: bool,
    pub compressed_open: bool,
    pub poster: Option<Pixels>,
    pub thumb: Option<Pixels>,
}

pub struct Inspection {
    pub key: String,
    pub label: String,
    pub side: Side,
    pub copy: FileCopy,
    pub details: Load<FileInfo>,
    sections: [bool; 5],
    request: Option<JoinHandle<()>>,
    generation: u64,
}

#[derive(Clone, Copy)]
pub enum InspectorSection {
    Summary = 0,
    Vmaf = 1,
    #[cfg(not(target_arch = "wasm32"))]
    Sample = 2,
    Streams = 3,
    Compression = 4,
}

#[derive(Clone, Copy, Default)]
pub struct HistoryFilters {
    pub outcome: &'static str,
    pub kind: &'static str,
}

impl Inspection {
    pub fn section_open(&self, section: InspectorSection) -> bool {
        self.sections[section as usize]
    }
}

fn shelf_index(kind: Kind, side: Side) -> usize {
    kind as usize * 2 + side as usize
}

pub fn job_folder(job: &Job) -> Option<&str> {
    let media = job.media.as_ref()?;
    if let Some(folder) = media.folder.as_deref().filter(|folder| !folder.is_empty()) {
        return Some(folder);
    }
    media.browse_path.as_deref().and_then(folder_from_path)
}

fn folder_from_path(path: &str) -> Option<&str> {
    let parts: Vec<_> = path.split('/').collect();
    let index = parts
        .iter()
        .position(|part| *part == "raw" || *part == "compressed")?;
    parts
        .get(index + 2)
        .copied()
        .filter(|folder| !folder.is_empty())
}

fn kind_from_path(path: &str) -> Option<Kind> {
    let parts: Vec<_> = path.split('/').collect();
    parts.windows(2).find_map(|pair| {
        if pair[0] == "raw" || pair[0] == "compressed" {
            match pair[1] {
                "movie" => Some(Kind::Movie),
                "tv" => Some(Kind::Tv),
                _ => None,
            }
        } else {
            None
        }
    })
}

fn title_matches(title: &Title, folder: &str, imdb: Option<&str>) -> bool {
    title.folder == folder
        || title.raw_folder == folder
        || title.compressed_folder == folder
        || imdb.is_some_and(|id| title.imdb().as_deref() == Some(id))
}

fn job_uses_title(job: &Job, title: &Title, kind: Kind) -> bool {
    if job.finished {
        return false;
    }
    let Some(media) = &job.media else {
        return false;
    };
    let names = [
        title.folder.as_str(),
        title.raw_folder.as_str(),
        title.compressed_folder.as_str(),
    ];
    if media
        .folder
        .as_deref()
        .is_some_and(|folder| names.contains(&folder))
    {
        return true;
    }
    ["raw", "compressed"].into_iter().any(|tree| {
        names.iter().filter(|name| !name.is_empty()).any(|name| {
            let prefix = format!("{tree}/{}/{name}/", kind.wire());
            [media.input.as_deref(), media.output.as_deref()]
                .into_iter()
                .flatten()
                .any(|path| path.starts_with(&prefix))
        })
    })
}

enum Update {
    Titles(u64, Kind, Side, ReadResult<Vec<Title>>),
    Catalog(u64, Result<Catalog>),
    Missing(u64, Result<HashMap<String, MissingCopies>>),
    Detail(u64, ReadResult<Detail>),
    Artwork(u64, Option<Pixels>, Option<Pixels>),
    Inspection(String, u64, Result<FileInfo>),
    Jobs(u64, ReadResult<JobPage>),
    JobChange(u64, Result<()>, Result<JobPage>),
    Poster(usize, u64, String, Option<Pixels>),
    QueuePoster(u64, String, Option<Pixels>),
    History(Option<u64>, Result<JobPage>),
    Progress(u64, Job),
    StreamClosed(u64),
    Action(ActionUpdate),
}

pub struct State {
    pub server: String,
    pub standalone_pwa: bool,
    pub offline: bool,
    pub connection_error: Option<String>,
    pub queue_open: bool,
    pub sidebar_collapsed: bool,
    pub navigation: DrawerState,
    pub history_open: bool,
    pub kind: Kind,
    pub query: TextEdit,
    pub library_scroll: f32,
    pub restore_library_scroll: bool,
    pub shelves: [Shelf; 4],
    pub catalog: Load<Catalog>,
    pub local_only: bool,
    pub missing: Load<HashMap<String, MissingCopies>>,
    pub project: Option<Project>,
    pub detail: Load<Detail>,
    pub inspections: Vec<Inspection>,
    pub active_inspection: Option<String>,
    pub closing_inspection: Option<Inspection>,
    pub jobs: Load<JobPage>,
    pub queue_posters: Posters,
    pub queue_sortable: SortableState,
    pub pending_queue_order: Option<Vec<u64>>,
    pub queue_busy: bool,
    pub queue_error: Option<String>,
    pub confirm_cancel: Option<u64>,
    pub history: Load<JobPage>,
    pub history_query: TextEdit,
    pub history_filters: HistoryFilters,
    pub history_filter_draft: Option<HistoryFilters>,
    pub history_kind_picker: SelectState,
    pub history_expanded: HashSet<u64>,
    #[cfg(not(target_arch = "wasm32"))]
    pub preview: Option<Preview>,
    #[cfg(not(target_arch = "wasm32"))]
    pub position: u8,
    pub actions: Actions,
    image_cache: ImageCache,
    client: Option<Client>,
    runtime: Option<Runtime>,
    send: Sender<Update>,
    receive: Receiver<Update>,
    waker: Option<Waker>,
    catalog_request: Option<JoinHandle<()>>,
    missing_request: Option<JoinHandle<()>>,
    detail_request: Option<JoinHandle<()>>,
    artwork_request: Option<JoinHandle<()>>,
    title_generation: u64,
    detail_generation: u64,
    artwork_generation: u64,
    inspection_generation: u64,
    refresh_project_artwork: bool,
    job_generation: u64,
    job_request: Option<JoinHandle<()>>,
    stream_generation: u64,
    watched: Option<(u64, JoinHandle<()>)>,
    next_jobs: Instant,
    next_library: Instant,
    next_detail: Instant,
    detail_retry: Retry,
    jobs_retry: Retry,
    next_verification: Option<Instant>,
    project_cache: VecDeque<CachedProject>,
    api_reachable: Option<bool>,
    api_response_at: Option<Instant>,
    connected_once: bool,
    recovering: bool,
    last_recovery: Option<Instant>,
    refresh_inspector_after_detail: bool,
}

impl State {
    pub fn new() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let server = std::env::var("MEDIA_MANAGER_URL")
            .unwrap_or_else(|_| media_client::DEFAULT_SERVER.into());
        #[cfg(target_arch = "wasm32")]
        let server = web_sys::window()
            .and_then(|window| window.location().origin().ok())
            .unwrap_or_default();
        #[cfg(target_arch = "wasm32")]
        let standalone_pwa = web_sys::window()
            .and_then(|window| {
                js_sys::Reflect::get(
                    &window,
                    &wasm_bindgen::JsValue::from_str("__MEDIA_MANAGER_STANDALONE__"),
                )
                .ok()
            })
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        #[cfg(not(target_arch = "wasm32"))]
        let standalone_pwa = false;
        let (send, receive) = mpsc::channel();
        Self {
            server,
            standalone_pwa,
            offline: false,
            connection_error: None,
            queue_open: false,
            sidebar_collapsed: false,
            navigation: DrawerState::new(),
            history_open: false,
            kind: Kind::Movie,
            query: TextEdit::new(""),
            library_scroll: 0.0,
            restore_library_scroll: false,
            shelves: std::array::from_fn(|_| Shelf::default()),
            catalog: Load::default(),
            local_only: false,
            missing: Load::default(),
            project: None,
            detail: Load::default(),
            inspections: Vec::new(),
            active_inspection: None,
            closing_inspection: None,
            jobs: Load::default(),
            queue_posters: Posters::default(),
            queue_sortable: SortableState::new().cancel_outside_bounds_x(24.0),
            pending_queue_order: None,
            queue_busy: false,
            queue_error: None,
            confirm_cancel: None,
            history: Load::default(),
            history_query: TextEdit::new(""),
            history_filters: HistoryFilters::default(),
            history_filter_draft: None,
            history_kind_picker: SelectState::default(),
            history_expanded: HashSet::new(),
            #[cfg(not(target_arch = "wasm32"))]
            preview: None,
            #[cfg(not(target_arch = "wasm32"))]
            position: 10,
            actions: Actions::default(),
            image_cache: ImageCache::new(),
            client: None,
            runtime: None,
            send,
            receive,
            waker: None,
            catalog_request: None,
            missing_request: None,
            detail_request: None,
            artwork_request: None,
            title_generation: 0,
            detail_generation: 0,
            artwork_generation: 0,
            inspection_generation: 0,
            refresh_project_artwork: false,
            job_generation: 0,
            job_request: None,
            stream_generation: 0,
            watched: None,
            next_jobs: Instant::now(),
            next_library: Instant::now(),
            next_detail: Instant::now(),
            detail_retry: Retry::default(),
            jobs_retry: Retry::default(),
            next_verification: None,
            project_cache: VecDeque::new(),
            api_reachable: None,
            api_response_at: None,
            connected_once: false,
            recovering: false,
            last_recovery: None,
            refresh_inspector_after_detail: false,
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
        F: FnOnce(Client) -> Fut + TaskBound + 'static,
        Fut: Future<Output = Update> + TaskBound + 'static,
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
        self.title_generation += 1;
        let kind = self.kind;
        for side in [Side::Local, Side::Remote] {
            self.shelves[shelf_index(kind, side)].retry = Retry::default();
            self.load_shelf(side);
        }
        for request in [&mut self.catalog_request, &mut self.missing_request] {
            if let Some(task) = request.take() {
                task.abort();
            }
        }
        self.load_library_extras();
    }

    fn load_library_extras(&mut self) {
        let generation = self.title_generation;
        let kind = self.kind;
        if kind == Kind::Movie && self.catalog_request.is_none() {
            self.catalog_request = self.spawn_request(move |client| async move {
                Update::Catalog(generation, client.movies().await)
            });
        }
        if self.local_only && self.missing_request.is_none() {
            self.missing_request = self.spawn_request(move |client| async move {
                Update::Missing(generation, client.local_only(kind).await)
            });
            if self.missing_request.is_some() {
                self.missing.start();
            }
        }
    }

    fn load_shelf(&mut self, side: Side) {
        let kind = self.kind;
        let index = shelf_index(kind, side);
        if let Some(request) = self.shelves[index].request.take() {
            request.abort();
        }
        let generation = self.title_generation;
        let attempt = self.shelves[index].retry.attempt;
        let request = self.spawn_request(move |client| async move {
            Update::Titles(
                generation,
                kind,
                side,
                client.read_titles(kind, side, attempt).await,
            )
        });
        let shelf = &mut self.shelves[index];
        if request.is_some() {
            shelf.titles.start();
        }
        shelf.request = request;
    }

    pub fn refresh_detail(&mut self) {
        self.detail_retry = Retry::default();
        self.load_detail(false);
    }

    pub fn retry_detail(&mut self) {
        self.detail.stale = true;
        self.detail_retry = Retry::default();
        self.load_detail(true);
    }

    fn load_detail(&mut self, fresh: bool) {
        if let Some(task) = self.detail_request.take() {
            task.abort();
        }
        self.next_verification = None;
        self.next_detail = Instant::now() + Duration::from_secs(30);
        self.detail_generation += 1;
        let Some(folder) = self.project.as_ref().map(|p| p.title.folder.clone()) else {
            return;
        };
        let (kind, generation) = (self.kind, self.detail_generation);
        let attempt = self.detail_retry.attempt;
        self.detail_request = self.spawn_request(move |client| async move {
            Update::Detail(
                generation,
                client.read_comparison(kind, &folder, fresh, attempt).await,
            )
        });
        if self.detail_request.is_some() {
            self.detail.start();
        }
    }

    pub fn open_project(&mut self, title: Title, side: Side) {
        self.close_project();
        self.restore_library_scroll = true;
        if let Some(index) = self.project_cache.iter().position(|cached| {
            cached.server == self.server
                && cached.kind == self.kind
                && cached.folder == title.folder
        }) {
            let cached = self.project_cache.remove(index).unwrap();
            self.detail.value = Some(cached.detail.clone());
            self.detail.observed = Some(cached.observed);
            self.detail.stale = true;
            self.project_cache.push_front(cached);
        }
        self.project = Some(Project {
            title,
            side,
            raw_open: true,
            compressed_open: true,
            poster: None,
            thumb: None,
        });
        self.load_project_artwork();
        self.refresh_detail();
    }

    fn load_project_artwork(&mut self) {
        let Some(project) = &self.project else { return };
        let (art, side) = (project.title.clone(), project.side);
        if let Some(task) = self.artwork_request.take() {
            task.abort();
        }
        self.artwork_generation += 1;
        let generation = self.artwork_generation;
        let other = if side == Side::Local {
            Side::Remote
        } else {
            Side::Local
        };
        let alternate = self
            .shelf(other)
            .titles
            .value
            .iter()
            .flatten()
            .find(|title| {
                title.folder == art.folder
                    || art
                        .imdb()
                        .is_some_and(|id| title.imdb().as_deref() == Some(&id))
            })
            .cloned();
        let cache = self.image_cache.clone();
        self.artwork_request = self.spawn_request(move |client| async move {
            let mut poster_urls = client.poster_urls(&art, side);
            let mut thumb_urls = client.thumb_urls(&art, side);
            if let Some(alternate) = alternate {
                poster_urls.extend(client.poster_urls(&alternate, other));
                thumb_urls.extend(client.thumb_urls(&alternate, other));
            }
            let (poster, thumb) = tokio::join!(
                load_image(&client, poster_urls, (320, 480), &cache),
                load_image(&client, thumb_urls, (480, 270), &cache),
            );
            Update::Artwork(generation, poster, thumb)
        });
    }

    fn refresh_saved_artwork(&mut self) {
        self.refresh_project_artwork = true;
        for shelf in &mut self.shelves {
            shelf.posters.reset();
        }
        self.queue_posters.reset();
        self.refresh_changed_library();
    }

    pub fn close_project(&mut self) {
        self.close_action_dialogs();
        self.clear_verified_copies();
        self.close_inspections();
        self.project = None;
        self.refresh_project_artwork = false;
        self.detail = Load::default();
        self.refresh_inspector_after_detail = false;
        self.artwork_generation += 1;
        if let Some(request) = self.artwork_request.take() {
            request.abort();
        }
        self.refresh_detail();
    }

    pub fn toggle_sidebar(&mut self) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
    }

    pub fn open_library(&mut self) {
        if !self.queue_open {
            self.close_project();
        }
        self.queue_open = false;
    }

    pub fn browse(&mut self, kind: Kind) {
        if kind == self.kind {
            return;
        }
        self.kind = kind;
        self.close_project();
        self.missing = Load::default();
        self.refresh_library();
    }

    pub fn shelf(&self, side: Side) -> &Shelf {
        &self.shelves[shelf_index(self.kind, side)]
    }

    pub fn active_title_job(&self, title: &Title, kind: Kind) -> Option<&Job> {
        self.jobs
            .value
            .iter()
            .flat_map(|page| &page.jobs)
            .find(|job| job_uses_title(job, title, kind))
    }

    pub fn movie(&self, title: &Title) -> Option<&Movie> {
        if self.kind != Kind::Movie {
            return None;
        }
        let movies = self.catalog.value.as_ref()?.movies.as_ref()?;
        movies
            .iter()
            .find(|movie| movie.folder == title.folder || movie.folder == title.raw_folder)
            .or_else(|| {
                let id = title.imdb()?;
                movies.iter().find(|movie| movie.imdb == id)
            })
    }

    pub fn toggle_local_only(&mut self) {
        self.local_only = !self.local_only;
        self.missing = Load::default();
        self.refresh_library();
    }

    pub fn active_inspection(&self) -> Option<&Inspection> {
        let key = self.active_inspection.as_deref()?;
        self.inspections.iter().find(|info| info.key == key)
    }

    pub fn close_inspections(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.preview = None;
        }
        for info in &mut self.inspections {
            if let Some(task) = info.request.take() {
                task.abort();
            }
        }
        self.inspections.clear();
        self.active_inspection = None;
        self.closing_inspection = None;
    }

    pub fn toggle_inspection_section(&mut self, section: InspectorSection) {
        if let Some(info) = self
            .inspections
            .iter_mut()
            .find(|info| Some(&info.key) == self.active_inspection.as_ref())
        {
            info.sections[section as usize] = !info.section_open(section);
        }
    }

    pub fn close_inspection(&mut self, key: &str) {
        let Some(index) = self.inspections.iter().position(|info| info.key == key) else {
            return;
        };
        let mut closed = self.inspections.remove(index);
        if let Some(task) = closed.request.take() {
            task.abort();
        }
        if self.inspections.is_empty() {
            self.closing_inspection = Some(closed);
        }
        if self.active_inspection.as_deref() == Some(key) {
            self.active_inspection = self
                .inspections
                .get(index)
                .or_else(|| self.inspections.last())
                .map(|info| info.key.clone());
        }
    }

    pub fn select_inspection(&mut self, key: String) {
        if let Some(info) = self.inspections.iter().find(|info| info.key == key) {
            let refresh = info.details.stale && self.comparison_current(&[info.side]);
            self.active_inspection = Some(key.clone());
            if refresh {
                self.load_inspection(&key, false);
            }
        }
    }

    pub fn inspect(&mut self, label: String, side: Side, copy: FileCopy) {
        self.closing_inspection = None;
        let key = format!("{side}:{}", copy.path);
        if let Some(info) = self.inspections.iter_mut().find(|info| info.key == key) {
            self.active_inspection = Some(key.clone());
            let changed = info.copy.revision != copy.revision;
            info.label = label;
            info.copy = copy;
            if changed {
                info.details = Load::default();
            }
            if changed || info.details.value.is_none() {
                self.load_inspection(&key, false);
            }
            return;
        }
        self.inspections.push(Inspection {
            key: key.clone(),
            label,
            side,
            copy,
            details: Load::default(),
            sections: [true, false, false, false, false],
            request: None,
            generation: 0,
        });
        self.active_inspection = Some(key.clone());
        self.load_inspection(&key, false);
    }

    pub fn reload_active_inspection(&mut self, refresh: bool) {
        if let Some(key) = self.active_inspection.clone() {
            self.load_inspection(&key, refresh);
        }
    }

    pub fn load_inspection(&mut self, key: &str, refresh: bool) {
        let Some(index) = self.inspections.iter().position(|info| info.key == key) else {
            return;
        };
        if !self.inspections[index].copy.is_video() {
            return;
        }
        if let Some(request) = self.inspections[index].request.take() {
            request.abort();
        }
        self.inspection_generation += 1;
        let generation = self.inspection_generation;
        self.inspections[index].generation = generation;
        let side = self.inspections[index].side;
        let copy = self.inspections[index].copy.clone();
        let key = key.to_owned();
        let request = self.spawn_request(move |client| async move {
            Update::Inspection(
                key,
                generation,
                client.file_info(side, &copy, refresh).await,
            )
        });
        let info = &mut self.inspections[index];
        info.request = request;
        if info.request.is_some() {
            info.details.start();
        }
    }

    pub fn reload_library(&mut self) {
        for side in [Side::Local, Side::Remote] {
            self.shelves[shelf_index(self.kind, side)].posters.reset();
        }
        self.refresh_library();
    }

    fn find_job_metadata(&self, folder: &str, kind: Kind) -> Option<(Title, Side)> {
        let imdb = media_client::imdb_id(folder);
        for side in [Side::Local, Side::Remote] {
            if let Some(title) = self.shelves[shelf_index(kind, side)]
                .titles
                .value
                .iter()
                .flatten()
                .find(|title| title_matches(title, folder, imdb.as_deref()))
            {
                return Some((title.clone(), side));
            }
        }
        if kind == Kind::Movie
            && self.kind == Kind::Movie
            && let Some(movie) = self
                .catalog
                .value
                .as_ref()
                .and_then(|catalog| catalog.movies.as_ref())
                .and_then(|movies| {
                    movies.iter().find(|movie| {
                        movie.folder == folder || imdb.as_deref().is_some_and(|id| movie.imdb == id)
                    })
                })
        {
            return Some((
                Title {
                    folder: movie.folder.clone(),
                    ..Title::default()
                },
                Side::Local,
            ));
        }
        None
    }

    pub fn job_kind(&self, job: &Job) -> Kind {
        if let Some(media) = &job.media {
            for path in [
                media.browse_path.as_deref(),
                media.input.as_deref(),
                media.output.as_deref(),
            ]
            .into_iter()
            .flatten()
            {
                if let Some(kind) = kind_from_path(path) {
                    return kind;
                }
            }
        }
        if let Some(folder) = job_folder(job) {
            let imdb = media_client::imdb_id(folder);
            for kind in [Kind::Movie, Kind::Tv] {
                for side in [Side::Local, Side::Remote] {
                    if self.shelves[shelf_index(kind, side)]
                        .titles
                        .value
                        .iter()
                        .flatten()
                        .any(|title| title_matches(title, folder, imdb.as_deref()))
                    {
                        return kind;
                    }
                }
            }
        }
        self.kind
    }

    pub fn job_target(&self, job: &Job) -> Option<(Title, Side, Kind)> {
        let folder = job_folder(job)?;
        let kind = self.job_kind(job);
        let side = if job.media.as_ref().and_then(|media| media.kind.as_deref()) == Some("download")
        {
            Side::Remote
        } else {
            Side::Local
        };
        if let Some((title, side)) = self.find_job_metadata(folder, kind) {
            return Some((title, side, kind));
        }
        Some((
            Title {
                folder: folder.to_owned(),
                ..Title::default()
            },
            side,
            kind,
        ))
    }

    pub fn running_job(&self) -> Option<&Job> {
        self.jobs
            .value
            .iter()
            .flat_map(|page| &page.jobs)
            .find(|job| {
                !job.finished
                    && !matches!(job.status.as_str(), "queued" | "paused")
                    && !job.cleaning_up
            })
    }

    pub fn job_title(&self, job: &Job) -> String {
        if let Some((title, _, _)) = self.job_target(job) {
            let name = title.name().trim();
            if !name.is_empty() {
                return name.to_owned();
            }
        }
        job.label.split(" · ").next().unwrap_or("Job").to_owned()
    }

    pub fn load_queue_posters(&mut self) {
        if !self.queue_open {
            return;
        }
        let Some(runtime) = self.runtime.as_ref() else {
            return;
        };
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(waker) = self.waker.clone() else {
            return;
        };
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        let jobs = self
            .jobs
            .value
            .iter()
            .flat_map(|page| &page.jobs)
            .chain(self.history.value.iter().flat_map(|page| &page.jobs));
        for job in jobs {
            let Some(folder) = job_folder(job) else {
                continue;
            };
            if !seen.insert(folder.to_owned()) {
                continue;
            }
            let kind = self.job_kind(job);
            let (title, side) = self.find_job_metadata(folder, kind).unwrap_or_else(|| {
                (
                    Title {
                        folder: folder.to_owned(),
                        ..Title::default()
                    },
                    Side::Local,
                )
            });
            let urls = client.job_poster_urls(&title, Some(side), folder);
            entries.push((folder.to_owned(), urls));
        }
        let send = self.send.clone();
        let cache = self.image_cache.clone();
        self.queue_posters.load_entries(
            runtime,
            client,
            entries,
            cache,
            move |generation, folder, pixels| {
                if send
                    .send(Update::QueuePoster(generation, folder, pixels))
                    .is_ok()
                {
                    waker();
                }
            },
        );
    }

    fn load_posters(&mut self, side: Side) {
        let index = shelf_index(self.kind, side);
        let shelf = &mut self.shelves[index];
        if let (Some(runtime), Some(client), Some(titles), Some(waker)) = (
            &self.runtime,
            &self.client,
            &shelf.titles.value,
            &self.waker,
        ) {
            let send = self.send.clone();
            let waker = waker.clone();
            shelf.posters.load(
                runtime,
                client.clone(),
                side,
                titles,
                self.image_cache.clone(),
                move |generation, folder, pixels| {
                    if send
                        .send(Update::Poster(index, generation, folder, pixels))
                        .is_ok()
                    {
                        waker();
                    }
                },
            );
        }
    }

    pub fn open_queue(&mut self) {
        self.close_action_dialogs();
        self.queue_open = true;
        self.close_inspections();
        self.refresh_jobs();
        self.load_queue_posters();
    }

    pub fn open_job_title(&mut self, title: Title, side: Side, kind: Kind) {
        self.queue_open = false;
        if self.kind != kind {
            self.browse(kind);
        }
        self.open_project(title, side);
    }

    pub fn refresh_jobs(&mut self) {
        if self.jobs.pending || self.queue_busy {
            return;
        }
        self.next_jobs = Instant::now() + Duration::from_secs(4);
        let generation = self.job_generation;
        let attempt = self.jobs_retry.attempt;
        self.job_request = self.spawn_request(move |client| async move {
            Update::Jobs(generation, client.read_jobs(attempt).await)
        });
        if self.job_request.is_some() {
            self.jobs.start();
        }
    }

    fn invalidate_job_request(&mut self) {
        self.job_generation += 1;
        if let Some(task) = self.job_request.take() {
            task.abort();
        }
        self.jobs.pending = false;
    }

    pub fn refresh_jobs_on_wake(&mut self) {
        self.invalidate_job_request();
        self.jobs.stale = true;
        if let Some((_, task)) = self.watched.take() {
            task.abort();
        }
        // An in-flight queue action is allowed to finish. Its response will
        // release queue_busy, then poll will fetch a new snapshot.
        self.next_jobs = Instant::now();
        self.jobs_retry = Retry::default();
        self.refresh_jobs();
    }

    pub fn recover_connection(&mut self) -> bool {
        let now = Instant::now();
        if self.offline
            || self.runtime.is_none()
            || self
                .last_recovery
                .is_some_and(|last| now.duration_since(last) < Duration::from_secs(2))
        {
            return false;
        }
        self.last_recovery = Some(now);
        self.recovering = true;
        self.api_reachable = None;
        self.api_response_at = None;
        self.mark_inventory_stale();
        if let Some(task) = self.artwork_request.take() {
            task.abort();
        }
        self.artwork_generation += 1;
        self.refresh_project_artwork = self.project.is_some();
        for info in &mut self.inspections {
            if let Some(request) = info.request.take() {
                request.abort();
            }
            info.generation += 1;
            info.details.pending = false;
            info.details.stale = true;
        }
        self.refresh_inspector_after_detail = true;
        self.refresh_jobs_on_wake();
        self.refresh_library();
        self.retry_detail();
        true
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn recover_if_overdue(&mut self) -> bool {
        Instant::now() >= self.next_library && self.recover_connection()
    }

    fn mark_inventory_stale(&mut self) {
        for shelf in &mut self.shelves {
            shelf.titles.stale = true;
        }
        self.missing.stale = true;
        self.detail.stale = true;
        self.next_verification = None;
        if !self.actions.busy {
            self.close_action_dialogs();
        }
    }

    pub(super) fn refresh_changed_library(&mut self) {
        self.project_cache.clear();
        self.invalidate_current_inventory();
    }

    pub(super) fn refresh_after_job(&mut self, job: &Job) {
        let Some(folder) = job_folder(job) else {
            self.refresh_changed_library();
            return;
        };
        let kind = job.media.as_ref().and_then(|media| {
            [&media.browse_path, &media.output, &media.input]
                .into_iter()
                .filter_map(|path| path.as_deref())
                .find_map(kind_from_path)
        });
        let matches = |title: &str, detail: Option<&Detail>| {
            title == folder
                || detail.is_some_and(|detail| {
                    detail.inventories.iter().any(|inventory| {
                        inventory.local_folder == folder || inventory.remote_folder == folder
                    })
                })
        };
        self.project_cache.retain(|cached| {
            kind.is_some_and(|kind| cached.kind != kind)
                || !matches(&cached.folder, Some(&cached.detail))
        });
        let affected = self.project.as_ref().is_some_and(|project| {
            kind.is_none_or(|kind| kind == self.kind)
                && (title_matches(&project.title, folder, None)
                    || matches(&project.title.folder, self.detail.value.as_ref()))
        });
        if affected {
            self.invalidate_current_inventory();
        } else if kind.is_none_or(|kind| kind == self.kind) {
            self.next_library = Instant::now();
        }
    }

    fn invalidate_current_inventory(&mut self) {
        self.detail.stale = true;
        for side in [Side::Local, Side::Remote] {
            self.shelves[shelf_index(self.kind, side)].titles.stale = true;
        }
        self.missing.stale = true;
        self.refresh_library();
        self.refresh_detail();
    }

    pub fn connection_status(&self) -> &'static str {
        if self.offline {
            return "Offline demo";
        }
        if self.connection_error.is_some() {
            return "Disconnected";
        }
        match self.api_reachable {
            Some(true)
                if [Side::Local, Side::Remote]
                    .into_iter()
                    .any(|side| self.shelf(side).titles.error.is_some())
                    || self.detail.value.as_ref().is_some_and(|detail| {
                        detail.inventories.iter().any(|inventory| {
                            inventory.local_error.is_some() || inventory.remote_error.is_some()
                        })
                    }) =>
            {
                "Degraded"
            }
            Some(true) => "Connected",
            _ if self.recovering || (self.connected_once && self.jobs_retry.at.is_some()) => {
                "Reconnecting"
            }
            Some(false) => "Disconnected",
            None => "Connecting",
        }
    }

    pub fn shelf_current(&self, side: Side) -> bool {
        let titles = &self.shelf(side).titles;
        !titles.stale && titles.error.is_none() && titles.value.is_some()
    }

    pub fn comparison_current(&self, sides: &[Side]) -> bool {
        self.detail.error.is_none()
            && !self.detail.stale
            && self.detail.value.as_ref().is_some_and(|detail| {
                !detail.inventories.is_empty()
                    && detail.inventories.iter().all(|inventory| {
                        sides.iter().all(|side| match side {
                            Side::Local => inventory.local_error.is_none(),
                            Side::Remote => inventory.remote_error.is_none(),
                        })
                    })
            })
    }

    fn observe_read<T>(&mut self, result: &ReadResult<T>, jobs: bool) {
        if result
            .as_ref()
            .err()
            .is_none_or(|error| error.reached_server())
        {
            self.api_reachable = Some(true);
            self.api_response_at = Some(Instant::now());
            self.connected_once = true;
            self.recovering = false;
        } else if self.api_reachable != Some(true)
            || (jobs
                && self
                    .api_response_at
                    .is_none_or(|at| at <= self.next_jobs - Duration::from_secs(4)))
        {
            if self.api_reachable == Some(true) {
                self.mark_inventory_stale();
                self.next_library = Instant::now();
                self.next_detail = Instant::now();
            }
            self.api_reachable = Some(false);
            self.recovering = false;
        }
    }

    fn apply_detail(&mut self, result: ReadResult<Detail>) {
        self.observe_read(&result, false);
        let loaded = result.is_ok();
        let partial = result.as_ref().is_ok_and(|detail| {
            detail.inventories.iter().any(|inventory| {
                inventory.local_error.is_some() || inventory.remote_error.is_some()
            })
        });
        let delay = result
            .as_ref()
            .err()
            .and_then(ReadError::retry_after)
            .or_else(|| {
                result.as_ref().ok().and_then(|detail| {
                    detail
                        .inventories
                        .iter()
                        .flat_map(|inventory| [&inventory.local_error, &inventory.remote_error])
                        .flatten()
                        .any(|error| !error.starts_with("set a Jellyfin SSH host"))
                        .then_some(Duration::ZERO)
                })
            });
        settle_retry(&mut self.detail_retry, delay);
        let previous = self.detail.observed;
        self.detail
            .finish(result.map_err(|error| error.to_string()));
        if partial {
            self.detail.observed = previous;
        }
        if !loaded {
            return;
        }
        if !partial
            && let (Some(project), Some(detail), Some(observed)) =
                (&self.project, &self.detail.value, self.detail.observed)
        {
            self.detail_retry = Retry::default();
            self.project_cache.retain(|cached| {
                cached.server == self.server
                    && (cached.kind != self.kind || cached.folder != project.title.folder)
            });
            self.project_cache.push_front(CachedProject {
                server: self.server.clone(),
                kind: self.kind,
                folder: project.title.folder.clone(),
                detail: detail.clone(),
                observed,
            });
            self.project_cache.truncate(20);
        }
        if !partial
            && self.detail.value.as_ref().is_some_and(|detail| {
                detail
                    .inventories
                    .iter()
                    .any(|inventory| inventory.checking_copies)
            })
        {
            self.next_verification = Some(Instant::now() + Duration::from_secs(5));
        }
        self.remember_verified_copies();
        self.refresh_inspection_copies();
        if self.refresh_inspector_after_detail
            && self.active_inspection().is_some_and(|info| {
                info.details.stale && !info.details.pending && self.comparison_current(&[info.side])
            })
        {
            self.refresh_inspector_after_detail = false;
            self.reload_active_inspection(false);
        }
    }

    pub fn queue_action(&mut self, action: JobAction) -> bool {
        if self.queue_busy || self.jobs.stale || self.jobs.error.is_some() {
            return false;
        }
        let pending_order = match &action {
            JobAction::Reorder { before, after } => {
                if !waiting_ids(self.jobs.value.as_ref()).eq(before.iter().copied()) {
                    self.queue_error = Some("Queue changed; try moving the job again.".into());
                    return false;
                }
                Some(after.clone())
            }
            _ => None,
        };
        let generation = self.job_generation + 1;
        if self
            .spawn_request(move |client| async move {
                let result = client.job_action(&action).await;
                Update::JobChange(generation, result, client.jobs().await)
            })
            .is_some()
        {
            self.queue_sortable.cancel();
            self.pending_queue_order = pending_order;
            self.queue_busy = true;
            self.queue_error = None;
            self.confirm_cancel = None;
            self.invalidate_job_request();
            return true;
        }
        false
    }

    pub fn cancellable_job(&self, id: u64) -> Option<&Job> {
        if self.queue_busy || self.jobs.stale || self.jobs.error.is_some() {
            return None;
        }
        self.jobs.value.as_ref()?.jobs.iter().find(|job| {
            job.id == id
                && !job.finished
                && !job.cleaning_up
                && matches!(job.status.as_str(), "running" | "queued" | "paused")
                && job.transfer_phase.as_deref() != Some("publishing")
        })
    }

    pub fn confirm_job_cancellation(&mut self, id: u64) {
        if self.confirm_cancel == Some(id) {
            self.confirm_cancel = None;
            if self.cancellable_job(id).is_some() {
                self.queue_action(JobAction::Cancel(id));
            }
        }
    }

    pub fn load_history(&mut self, before: Option<u64>) {
        if self.history.pending {
            return;
        }
        if self
            .spawn_request(move |client| async move {
                Update::History(before, client.history(before).await)
            })
            .is_some()
        {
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
        let generation = self.stream_generation + 1;
        if let Some(task) = self.spawn_request(move |client| async move {
            let _ = client
                .watch_job(id, |job| {
                    if send.send(Update::Progress(generation, job)).is_ok() {
                        waker();
                    }
                })
                .await;
            Update::StreamClosed(generation)
        }) {
            self.stream_generation = generation;
            self.watched = Some((id, task));
        }
    }

    pub fn has_preview(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.preview.is_some()
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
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
        #[cfg(not(target_arch = "wasm32"))]
        if let (Some(client), Some(runtime)) = (&self.client, &self.runtime) {
            let url = client.web_url();
            runtime.spawn_blocking(move || {
                let _ = std::process::Command::new("open").arg(url).status();
            });
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(window) = web_sys::window() {
            let _ = window.open_with_url_and_target_and_features("/", "_blank", "noopener");
        }
    }

    pub fn poll(&mut self, _: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        while let Ok(update) = self.receive.try_recv() {
            changed = true;
            match update {
                Update::Titles(generation, kind, side, result)
                    if generation == self.title_generation =>
                {
                    self.observe_read(&result, false);
                    let loaded = result.is_ok();
                    let shelf = &mut self.shelves[shelf_index(kind, side)];
                    shelf.request = None;
                    settle_retry(
                        &mut shelf.retry,
                        result.as_ref().err().and_then(ReadError::retry_after),
                    );
                    shelf
                        .titles
                        .finish(result.map_err(|error| error.to_string()));
                    if loaded && kind == self.kind {
                        if side == Side::Local
                            && self.actions.library_menu.as_ref().is_some_and(|menu| {
                                !self
                                    .shelf(Side::Local)
                                    .titles
                                    .value
                                    .iter()
                                    .flatten()
                                    .any(|title| title.folder == menu.folder)
                            })
                        {
                            self.actions.library_menu = None;
                        }
                        self.load_posters(side);
                        if let Some(project) =
                            self.project.as_ref().filter(|project| project.side == side)
                            && let Some(title) = self
                                .shelf(side)
                                .titles
                                .value
                                .iter()
                                .flatten()
                                .find(|title| {
                                    title_matches(
                                        title,
                                        &project.title.folder,
                                        project.title.imdb().as_deref(),
                                    )
                                })
                            && (title.artwork != project.title.artwork
                                || title.thumb != project.title.thumb
                                || title.poster_path != project.title.poster_path
                                || title.selected_poster != project.title.selected_poster
                                || title.has_poster != project.title.has_poster
                                || self.refresh_project_artwork)
                        {
                            let title = title.clone();
                            self.project.as_mut().unwrap().title = title;
                            self.refresh_project_artwork = false;
                            self.load_project_artwork();
                        }
                    }
                }
                Update::Catalog(generation, result) if generation == self.title_generation => {
                    self.catalog_request = None;
                    self.catalog.finish(result);
                }
                Update::Detail(generation, result) if generation == self.detail_generation => {
                    self.detail_request = None;
                    self.apply_detail(result);
                }
                Update::Missing(generation, result) if generation == self.title_generation => {
                    self.missing_request = None;
                    self.missing.finish(result);
                }
                Update::Artwork(generation, poster, thumb)
                    if generation == self.artwork_generation =>
                {
                    if let Some(project) = &mut self.project {
                        project.poster = poster;
                        project.thumb = thumb;
                    }
                }
                Update::Inspection(key, generation, result) => {
                    if let Some(info) = self
                        .inspections
                        .iter_mut()
                        .find(|info| info.key == key && info.generation == generation)
                    {
                        info.details.finish(result);
                    }
                }
                Update::Jobs(generation, result) if generation == self.job_generation => {
                    self.observe_read(&result, true);
                    if result.is_ok() {
                        self.jobs_retry = Retry::default();
                    } else {
                        settle_retry(
                            &mut self.jobs_retry,
                            result.as_ref().err().and_then(ReadError::retry_after),
                        );
                        self.next_jobs = self.jobs_retry.at.unwrap_or_else(|| {
                            let periodic = Instant::now() + Duration::from_secs(30);
                            self.jobs_retry
                                .not_before
                                .map_or(periodic, |at| at.max(periodic))
                        });
                    }
                    // Rune keeps the source index from the start of the gesture.
                    if self.queue_sortable.is_held() || self.queue_sortable.is_active() {
                        match &result {
                            Ok(page)
                                if !waiting_ids(self.jobs.value.as_ref())
                                    .eq(waiting_ids(Some(page))) =>
                            {
                                self.queue_sortable.cancel();
                                self.queue_error =
                                    Some("Queue changed; try moving the job again.".into());
                            }
                            Err(_) => {
                                self.queue_sortable.cancel();
                            }
                            _ => {}
                        }
                    }
                    self.apply_jobs(result.map_err(|error| error.to_string()));
                }
                Update::JobChange(generation, result, snapshot) => {
                    if self.pending_queue_order.take().is_some() {
                        tx.instant();
                    }
                    self.queue_busy = false;
                    self.queue_error = result.err();
                    if generation == self.job_generation {
                        self.next_jobs = Instant::now() + Duration::from_secs(4);
                        self.apply_jobs(snapshot);
                    }
                }
                Update::Poster(index, generation, folder, pixels) => self.shelves[index]
                    .posters
                    .accept(generation, folder, pixels),
                Update::QueuePoster(generation, folder, pixels) => {
                    self.queue_posters.accept(generation, folder, pixels)
                }
                Update::History(before, result) => {
                    let result = result.map(|mut page| {
                        if before.is_some()
                            && let Some(previous) = self.history.value.take()
                        {
                            let mut jobs = previous.jobs;
                            jobs.append(&mut page.jobs);
                            jobs.sort_by_key(|job| std::cmp::Reverse(job.id));
                            jobs.dedup_by_key(|job| job.id);
                            page.jobs = jobs;
                        }
                        page
                    });
                    self.history.finish(result);
                    self.load_queue_posters();
                }
                Update::Progress(generation, job)
                    if self.watched.is_some() && generation == self.stream_generation =>
                {
                    if job.finished {
                        self.finish_job_notice(&job);
                    }
                    if let Some(existing) = self.jobs.value.as_mut().and_then(|page| {
                        page.jobs
                            .iter_mut()
                            .find(|existing| existing.id == job.id && !existing.finished)
                    }) {
                        *existing = job;
                        if existing.finished {
                            self.refresh_jobs();
                        }
                    }
                }
                Update::StreamClosed(generation) if generation == self.stream_generation => {
                    self.watched = None;
                }
                Update::Action(update) => self.apply_action_update(update),
                _ => {}
            }
        }
        if self
            .confirm_cancel
            .is_some_and(|id| self.cancellable_job(id).is_none())
        {
            self.confirm_cancel = None;
            changed = true;
        }
        if self.runtime.is_some() {
            let now = Instant::now();
            if now >= self.next_jobs && !self.jobs.pending && !self.queue_busy {
                if !self.jobs_retry.advance(now) {
                    self.jobs_retry = Retry::default();
                }
                self.refresh_jobs();
                changed = true;
            }
            let library_due = now >= self.next_library;
            if library_due {
                self.next_library = now + Duration::from_secs(30);
                self.load_library_extras();
            }
            for side in [Side::Local, Side::Remote] {
                let shelf = &mut self.shelves[shelf_index(self.kind, side)];
                if shelf.retry.advance(now) {
                    self.load_shelf(side);
                    changed = true;
                } else if library_due && !shelf.retry.waiting(now) && !shelf.titles.pending {
                    shelf.retry = Retry::default();
                    self.load_shelf(side);
                    changed = true;
                }
            }
            if self.detail_retry.advance(now) {
                self.load_detail(true);
                changed = true;
            } else if self.project.is_some()
                && !self.detail.pending
                && !self.detail_retry.waiting(now)
                && (now >= self.next_detail
                    || (!self.queue_open
                        && !self.has_preview()
                        && self.api_reachable == Some(true)
                        && self.next_verification.is_some_and(|at| now >= at)))
            {
                self.refresh_detail();
                changed = true;
            }
            tx.wake_after(Duration::from_secs(1));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(preview) = &mut self.preview {
            changed |= preview.poll(tx);
        }
        changed |= self.poll_actions();
        changed
    }

    fn apply_jobs(&mut self, snapshot: Result<JobPage>) {
        let loaded = snapshot.is_ok();
        if let Ok(page) = &snapshot {
            if let Some(previous) = self.jobs.value.as_ref() {
                self.actions.track_active(&previous.jobs);
            }
            self.observe_jobs(&page.jobs);
        }
        self.jobs.finish(snapshot);
        if loaded {
            self.watch_active();
            self.load_queue_posters();
        }
    }

    pub fn fixture(&mut self, queue: bool) {
        self.offline = true;
        self.queue_open = queue;
        let title = Title {
            folder: "Example Movie (1976)".into(),
            raw: true,
            compressed: true,
            ..Title::default()
        };
        self.shelves[0].titles.value = Some(vec![
            title.clone(),
            Title {
                folder: "Another Movie (2010)".into(),
                raw: false,
                compressed: true,
                ..Title::default()
            },
        ]);
        self.shelves[1].titles.value = Some(vec![title]);
        self.jobs.value = Some(JobPage {
            jobs: vec![Job {
                id: 217,
                label: "Encode · Example Movie".into(),
                status: "running".into(),
                finished: false,
                percent: 46.0,
                error: None,
                elapsed_seconds: 896.0,
                remaining_seconds: Some(3725.0),
                speed: Some("1.25".into()),
                bytes: 0,
                transfer_bytes_per_second: None,
                transfer_total_bytes: 0,
                can_pause: true,
                cleaning_up: false,
                transfer_phase: None,
                media: Some(media_client::JobMedia {
                    folder: Some("Example Movie (1976)".into()),
                    input: Some("raw/movie/Example Movie (1976)/Example Movie (1976).mkv".into()),
                    output: Some(
                        "compressed/movie/Example Movie (1976)/Example Movie - CRF 18.mp4".into(),
                    ),
                    kind: None,
                    browse_path: None,
                }),
                encode_pass: Some(1),
                queued_at: None,
                ended_at: None,
            }],
            next_before_id: None,
        });
    }

    pub fn fixture_project(&mut self) {
        self.fixture(false);
        let title = self.shelves[0].titles.value.as_ref().unwrap()[0].clone();
        self.open_project(title, Side::Local);
        self.detail.value = Some(Detail {
            inventories: vec![media_client::Inventory {
                tree: Tree::Compressed,
                local_folder: "Example Movie (1976)".into(),
                remote_folder: "Example Movie (1976)".into(),
                local_present: true,
                remote_present: true,
                cleanup: None,
                local_error: None,
                remote_error: None,
                fingerprint: Some("demo".into()),
                checking_copies: false,
            }],
            files: vec![TitleFile {
                id: "compressed/example".into(),
                name: "Example Movie - CRF 18.mp4".into(),
                tree: Tree::Compressed,
                local: Some(FileCopy {
                    path: "compressed/movie/Example Movie/Example Movie - CRF 18.mp4".into(),
                    revision: "demo".into(),
                    bytes: 5_400_000_000,
                    vmaf: vec![media_client::Quality {
                        score: 97.44,
                        full: true,
                        model: "vmaf_v0.6.1".into(),
                        rate: "24000/1001".into(),
                        width: 1920,
                        height: 1080,
                        start: 0.0,
                        duration: 4800.0,
                        frames: 115_000,
                        tested: 1_796_000_000_000,
                        raw: "raw/movie/Example Movie/Example Movie.mkv".into(),
                        output: "compressed/movie/Example Movie/Example Movie - CRF 18.mp4".into(),
                    }],
                    tag: Some(media_client::Tag {
                        role: "feature".into(),
                        label: "Main feature".into(),
                        version: Some("CRF 18".into()),
                        height: Some(1080),
                    }),
                    ..FileCopy::default()
                }),
                remote: Some(FileCopy {
                    path: "compressed/movie/Example Movie/Example Movie - CRF 18.mp4".into(),
                    revision: "demo-remote".into(),
                    bytes: 5_400_000_000,
                    tag: Some(media_client::Tag {
                        role: "feature".into(),
                        label: "Main feature".into(),
                        version: Some("CRF 18".into()),
                        height: Some(1080),
                    }),
                    ..FileCopy::default()
                }),
                source: None,
                check: None,
            }],
        });
    }
}

pub fn waiting_jobs(page: &JobPage) -> impl Iterator<Item = &Job> {
    page.jobs
        .iter()
        .filter(|job| !job.finished && job.status == "queued")
}

fn waiting_ids(page: Option<&JobPage>) -> impl Iterator<Item = u64> {
    page.into_iter().flat_map(waiting_jobs).map(|job| job.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Mods};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
    use tokio::net::TcpListener;

    #[test]
    fn retry_budget_is_bounded_and_respects_server_delay() {
        let mut retry = Retry::default();
        let mut now = Instant::now();
        let jitter = Duration::from_millis(125);
        for seconds in [1, 2, 4, 8] {
            retry.settle(Some(Duration::ZERO), now, jitter);
            assert!(!retry.advance(now + Duration::from_secs(seconds)));
            now += Duration::from_secs(seconds) + jitter;
            assert!(retry.advance(now));
        }
        let delay = Duration::from_secs(90);
        retry.settle(Some(delay), now, jitter);
        assert!(retry.at.is_none());
        assert!(retry.waiting(now + Duration::from_secs(30)));
        assert!(!retry.waiting(now + delay));
        let permanent = ReadError::Http {
            status: 403,
            message: "Forbidden".into(),
            retry_after: None,
        };
        retry.settle(permanent.retry_after(), now, jitter);
        assert!(!retry.waiting(now));
    }

    #[test]
    fn project_reopen_and_wake_revalidate_without_trusting_old_comparisons() {
        let mut state = State::new();
        state.fixture_project();
        state.offline = false;
        let detail = state.detail.value.as_ref().unwrap().clone();
        let title = state.project.as_ref().unwrap().title.clone();
        state.apply_detail(Ok(detail.clone()));
        state.close_project();
        state.open_project(
            Title {
                folder: "Another movie".into(),
                ..Title::default()
            },
            Side::Local,
        );
        assert!(state.detail.value.is_none());
        state.open_project(title, Side::Local);
        assert!(state.detail.value.is_some());
        assert!(state.detail.stale);
        assert!(!state.comparison_current(&[Side::Local, Side::Remote]));

        state.client = Some(Client::new("http://127.0.0.1:8080").unwrap());
        state.runtime = Some(
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
        );
        state.waker = Some(std::sync::Arc::new(|| {}));
        let old_request = state.detail_generation;
        assert!(state.recover_connection());
        assert!(!state.recover_connection(), "resume events should coalesce");
        assert!(state.shelf(Side::Local).titles.pending);
        assert!(state.detail.pending && state.detail.stale);
        state
            .send
            .send(Update::Detail(old_request, Ok(detail.clone())))
            .unwrap();
        state.poll(0.0, &mut Tx::default());
        assert!(state.detail.pending && state.detail.stale);

        let mut partial = detail.clone();
        partial.inventories[0].remote_error = Some("Jellyfin unreachable".into());
        partial.files[0].remote = None;
        let last_comparison = state.detail.observed;
        state
            .send
            .send(Update::Detail(state.detail_generation, Ok(partial)))
            .unwrap();
        state.poll(0.0, &mut Tx::default());
        assert_eq!(state.connection_status(), "Degraded");
        assert_eq!(state.detail.observed, last_comparison);
        assert!(state.comparison_current(&[Side::Local]));
        assert!(!state.comparison_current(&[Side::Remote]));
        assert!(state.detail_retry.at.is_some());

        state.detail_retry.at = Some(Instant::now());
        state.poll(0.0, &mut Tx::default());
        assert!(state.detail.pending);
        state
            .send
            .send(Update::Detail(state.detail_generation, Ok(detail)))
            .unwrap();
        state.poll(0.0, &mut Tx::default());
        assert!(state.comparison_current(&[Side::Local, Side::Remote]));
        assert_eq!(state.detail_retry.attempt, 0);
    }

    fn queue_fixture() -> (State, TcpListener) {
        let runtime = Runtime::new().unwrap();
        let listener = runtime.block_on(async { TcpListener::bind("127.0.0.1:0").await.unwrap() });
        let mut state = State::new();
        state.fixture(true);
        state.client =
            Some(Client::new(&format!("http://{}", listener.local_addr().unwrap())).unwrap());
        state.runtime = Some(runtime);
        state.waker = Some(std::sync::Arc::new(|| {}));
        (state, listener)
    }

    #[test]
    fn enter_in_the_cancel_dialog_starts_the_cancellation() {
        let (state, _listener) = queue_fixture();
        let mut app =
            rune::Runtime::new(state, crate::view::app, (960.0, 800.0), Env::new(true, 1.0));
        app.frame(0.0);
        let (x, y) = app.find("cancel-217").unwrap();
        app.pointer_down(x, y);
        app.pointer_up(x, y);
        app.frame(1.0 / 60.0);
        assert_eq!(app.state.confirm_cancel, Some(217));
        assert!(!app.state.queue_busy);

        app.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        app.frame(1.0 / 60.0);
        assert!(app.state.confirm_cancel.is_none());
        assert!(app.state.queue_busy);
    }

    #[test]
    fn history_appends_pages_and_job_outcomes_notify_once() {
        let mut state = State::new();
        state.fixture(false);
        let mut job = state.jobs.value.as_ref().unwrap().jobs[0].clone();
        let mut historical = job.clone();
        historical.id -= 1;
        historical.status = "completed".into();
        historical.finished = true;
        let snapshot = JobPage {
            jobs: vec![job.clone(), historical.clone()],
            next_before_id: None,
        };
        state.apply_jobs(Ok(snapshot));
        assert!(state.actions.notices.is_empty());
        state
            .send
            .send(Update::History(
                None,
                Ok(JobPage {
                    jobs: vec![historical.clone()],
                    next_before_id: Some(historical.id),
                }),
            ))
            .unwrap();
        state.poll(0.0, &mut Tx::default());
        let before = historical.id;
        historical.id -= 1;
        state
            .send
            .send(Update::History(
                Some(before),
                Ok(JobPage {
                    jobs: vec![historical],
                    next_before_id: None,
                }),
            ))
            .unwrap();
        state.poll(0.0, &mut Tx::default());
        assert_eq!(state.history.value.as_ref().unwrap().jobs.len(), 2);
        job.status = "failed".into();
        job.finished = true;
        state.observe_jobs(&[job.clone()]);
        state.observe_jobs(&[job.clone()]);
        assert_eq!(state.actions.notices.len(), 1);
        assert_eq!(state.actions.notices[0].job, Some(job.id));
        assert!(state.actions.notices[0].error);
        assert_eq!(state.history.value.as_ref().unwrap().jobs[0].id, job.id);
    }

    #[test]
    fn dragging_a_waiting_job_snaps_into_place_before_the_server_replies() {
        let (mut state, listener) = queue_fixture();
        let jobs = &mut state.jobs.value.as_mut().unwrap().jobs;
        for (id, status) in [
            (218, "queued"),
            (219, "queued"),
            (220, "queued"),
            (221, "paused"),
        ] {
            let mut job = jobs[0].clone();
            job.id = id;
            job.status = status.into();
            jobs.push(job);
        }

        let mut app =
            rune::Runtime::new(state, crate::view::app, (960.0, 800.0), Env::new(true, 1.0));
        app.frame(0.0);
        assert!(app.find("reorder-217").is_none());
        assert!(app.find("reorder-221").is_none());
        assert!(app.find("down-218").is_some());
        let (x, y) = app.find("reorder-218").unwrap();
        let (_, target_y) = app.find("job-220").unwrap();
        app.pointer_down(x, y);
        app.frame(1.0 / 60.0);
        app.pointer_move(x, (y + target_y) / 2.0);
        app.frame(1.0 / 60.0);
        app.pointer_move(x, target_y + 25.0);
        app.frame(1.0 / 60.0);
        assert!(app.state.queue_sortable.is_active());
        assert!(!app.state.queue_busy);
        app.pointer_up(x, target_y + 25.0);
        app.frame(1.0 / 60.0);
        assert!(app.state.queue_busy);
        let committed = ["job-219", "job-220", "job-218"].map(|key| app.find(key).unwrap());
        assert!(committed[0].1 < committed[1].1 && committed[1].1 < committed[2].1);
        assert!(app.find("reorder-218").is_some());
        assert!(app.find("cancel-217").is_some());
        for _ in 0..10 {
            app.frame(1.0 / 60.0);
            assert_eq!(
                ["job-219", "job-220", "job-218"].map(|key| app.find(key).unwrap()),
                committed
            );
        }

        app.state.runtime.as_ref().unwrap().block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                let (stream, _) = listener.accept().await.unwrap();
                let mut request = BufReader::new(stream);
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") {
                    assert_ne!(request.read_line(&mut headers).await.unwrap(), 0);
                }
                assert!(headers.starts_with("PUT /api/v1/jobs/order HTTP/1.1\r\n"));
                let expected = br#"{"after":[219,220,218],"before":[218,219,220]}"#;
                let mut body = vec![0; expected.len()];
                request.read_exact(&mut body).await.unwrap();
                assert_eq!(body, expected);
            })
            .await
            .unwrap();
        });

        let mut jobs = app.state.jobs.value.as_ref().unwrap().jobs.clone();
        let moved = jobs.remove(1);
        jobs.insert(3, moved);
        app.state
            .send
            .send(Update::JobChange(
                app.state.job_generation,
                Ok(()),
                Ok(JobPage {
                    jobs,
                    next_before_id: None,
                }),
            ))
            .unwrap();
        app.update(|s, tx| {
            s.poll(0.0, tx);
        });
        app.frame(1.0 / 60.0);
        assert!(!app.state.queue_busy);
        assert_eq!(
            ["job-219", "job-220", "job-218"].map(|key| app.find(key).unwrap()),
            committed
        );
    }

    #[test]
    fn wake_refreshes_immediately_and_ignores_pre_sleep_updates() {
        let mut state = State::new();
        state.fixture(false);
        state.client = Some(Client::new("http://127.0.0.1:8080").unwrap());
        // Drive the UI updates directly; this runtime doesn't run network tasks.
        state.runtime = Some(
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
        );
        state.waker = Some(std::sync::Arc::new(|| {}));
        state.next_library = Instant::now() + Duration::from_secs(60);

        state.refresh_jobs();
        state.watch_active();
        let old_request = state.job_generation;
        let old_stream = state.stream_generation;
        let mut job = state.jobs.value.as_ref().unwrap().jobs[0].clone();

        state.refresh_jobs_on_wake();
        assert!(
            state.jobs.pending,
            "wake starts a fresh request without waiting"
        );
        assert!(state.watched.is_none(), "wake drops the old stream");
        state
            .send
            .send(Update::Jobs(
                old_request,
                Err(ReadError::Transport("stale".into())),
            ))
            .unwrap();
        state.poll(0.0, &mut Tx::default());
        assert!(state.jobs.pending);
        assert!(state.jobs.error.is_none());

        job.percent = 60.0;
        state
            .send
            .send(Update::Jobs(
                state.job_generation,
                Ok(JobPage {
                    jobs: vec![job.clone()],
                    next_before_id: None,
                }),
            ))
            .unwrap();
        state.poll(0.0, &mut Tx::default());
        assert_eq!(state.watched.as_ref().map(|(id, _)| *id), Some(job.id));
        assert_ne!(state.stream_generation, old_stream);

        job.percent = 20.0;
        state.send.send(Update::Progress(old_stream, job)).unwrap();
        state.send.send(Update::StreamClosed(old_stream)).unwrap();
        state.poll(0.0, &mut Tx::default());
        assert!(state.watched.is_some());
        assert_eq!(state.jobs.value.unwrap().jobs[0].percent, 60.0);
    }
}
