use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use media_client::{
    ArtworkSelection, ArtworkUpload, Client, FileCopy, GalleryImage, Inventory, Job, OmdbMatch,
    Result, Side, Submission, TitleFile, Tree, Url,
};
use rune::{El, Key, Pixels, ScrollSpec, TextEdit, col, el, row, text};
use rune_kit_core::{Dialog, Kit};

use super::{Load, State, Update};
use crate::icons;
use crate::library::{image, search_field};
use crate::posters::load_image;
use crate::view::{body, button, icon_button, icon_button_box, muted, size, theme};

#[derive(Default)]
pub struct Actions {
    busy: bool,
    pub edit: Option<TagEdit>,
    transfer: Option<Transfer>,
    vmaf: Option<Vmaf>,
    artwork: Option<Artwork>,
    generation: u64,
    pub notices: Vec<Notice>,
    next_notice: u64,
    tracked_jobs: HashSet<u64>,
    checking_jobs: bool,
    completed_jobs: HashSet<u64>,
    job_baseline: Option<u64>,
    pub history_target: Option<u64>,
    pub history_job: Option<Job>,
    verified_copies: HashMap<(String, String), (String, String)>,
}

impl Actions {
    pub(super) fn track_active(&mut self, jobs: &[Job]) {
        self.tracked_jobs.extend(
            jobs.iter()
                .filter(|job| !job.finished && !self.completed_jobs.contains(&job.id))
                .map(|job| job.id),
        );
    }
}

pub(super) enum ActionUpdate {
    Saved(Result<Change>),
    Gallery(u64, Result<Vec<GalleryImage>>, Result<ArtworkSelection>),
    Search(u64, Result<Vec<OmdbMatch>>),
    ArtPreview(u64, String, Option<Pixels>),
    ArtThumbnail(u64, String, Option<Pixels>),
    ArtStatus(u64, Result<ArtworkUpload>),
    Reconciled(Vec<Job>),
    HistoryJob(u64, Result<Job>),
}

pub(super) enum Change {
    Tag(String, String),
    Queued(Option<&'static str>, Submission),
    Artwork,
}

pub struct Notice {
    pub id: u64,
    pub message: String,
    pub error: bool,
    pub job: Option<u64>,
    expires: Option<Instant>,
}

pub struct TagEdit {
    pub file: FileCopy,
    pub value: TextEdit,
}

struct Transfer {
    row_id: String,
    side: Side,
    file: FileCopy,
    inventory: Inventory,
    destination: TextEdit,
    approved: Option<String>,
}

struct Vmaf {
    output: FileCopy,
    references: Vec<FileCopy>,
    selected: Option<usize>,
    full: bool,
}

struct Artwork {
    folder: String,
    imdb: String,
    art: &'static str,
    tmdb: bool,
    query: TextEdit,
    gallery: Load<Vec<GalleryImage>>,
    matches: Load<Vec<OmdbMatch>>,
    selected: Option<String>,
    images: HashMap<String, Option<Pixels>>,
    thumbnails: HashMap<String, Option<Pixels>>,
    thumbnail_slots: Arc<tokio::sync::Semaphore>,
    current: Option<String>,
    status: Load<ArtworkUpload>,
    replace: bool,
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn transfer_side(state: &State, file: &TitleFile, inventory: &Inventory) -> Option<Side> {
    if inventory.fingerprint.is_none()
        || inventory.local_error.is_some()
        || inventory.remote_error.is_some()
    {
        return None;
    }
    let local = file.local.as_ref();
    let remote = file.remote.as_ref();
    match (local, remote) {
        (Some(local), None) if local.is_video() && !local.read_only => Some(Side::Local),
        (None, Some(remote)) if remote.is_video() && remote.bytes > 0 => Some(Side::Remote),
        (Some(local), Some(remote))
            if local.is_video()
                && !local.read_only
                && file
                    .check
                    .as_ref()
                    .is_some_and(|check| !check.verified && !check.checking)
                && local_changed(state, local, remote) =>
        {
            Some(Side::Local)
        }
        _ => None,
    }
}

fn local_changed(state: &State, local: &FileCopy, remote: &FileCopy) -> bool {
    state
        .actions
        .verified_copies
        .get(&(local.path.clone(), remote.path.clone()))
        .map_or_else(
            || local.modified > remote.modified && remote.modified > 0,
            |(previous_local, previous_remote)| {
                &local.revision != previous_local && &remote.revision == previous_remote
            },
        )
}

impl Transfer {
    fn replacement<'a>(&self, state: &'a State) -> Option<&'a FileCopy> {
        let name = self.destination.text.trim();
        let local = &self.file.name;
        let target = local
            .rsplit_once('/')
            .map_or_else(|| name.to_owned(), |(dir, _)| format!("{dir}/{name}"));
        state
            .detail
            .value
            .as_ref()?
            .files
            .iter()
            .filter(|file| file.tree == self.inventory.tree)
            .filter_map(|file| file.remote.as_ref())
            .find(|copy| copy.name == target)
    }

    fn can_submit(&self, state: &State) -> bool {
        if state.actions.busy || state.detail.error.is_some() {
            return false;
        }
        let Some(detail) = &state.detail.value else {
            return false;
        };
        if !detail.inventories.iter().any(|inventory| {
            inventory.tree == self.inventory.tree
                && inventory.fingerprint == self.inventory.fingerprint
        }) {
            return false;
        }
        if self.side == Side::Remote {
            return detail.files.iter().any(|file| {
                file.remote.as_ref().is_some_and(|copy| {
                    copy.path == self.file.path && copy.revision == self.file.revision
                })
            }) && !detail.files.iter().any(|file| {
                file.local
                    .as_ref()
                    .is_some_and(|copy| copy.path == self.destination.text)
            });
        }
        let name = self.destination.text.trim();
        valid_upload_name(name, basename(&self.file.path))
            && self.approved
                == self
                    .replacement(state)
                    .map(|copy| format!("{}:{}", copy.path, copy.revision))
    }
}

fn valid_upload_name(name: &str, original: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('.')
        && !name.contains(['/', '\\', '\r', '\n', '\0'])
        && name
            .rsplit_once('.')
            .zip(original.rsplit_once('.'))
            .is_some_and(|((_, ext), (_, original))| ext.eq_ignore_ascii_case(original))
}

impl State {
    fn write_action<F>(&mut self, work: impl FnOnce(Client) -> F + Send + 'static)
    where
        F: Future<Output = Result<Change>> + Send + 'static,
    {
        if self.actions.busy {
            return;
        }
        self.actions.busy = self
            .spawn_request(move |client| async move {
                Update::Action(ActionUpdate::Saved(work(client).await))
            })
            .is_some();
    }

    fn notify(&mut self, message: String, error: bool, job: Option<u64>) {
        self.actions.next_notice += 1;
        self.actions.notices.push(Notice {
            id: self.actions.next_notice,
            message,
            error,
            job,
            expires: (!error).then(|| Instant::now() + Duration::from_secs(7)),
        });
    }

    pub fn close_action_dialogs(&mut self) {
        if !self.actions.busy {
            self.actions.generation += 1;
            self.actions.edit = None;
            self.actions.transfer = None;
            self.actions.vmaf = None;
            self.actions.artwork = None;
        }
    }

    pub fn begin_tag(&mut self, file: FileCopy) {
        self.actions.edit = Some(TagEdit {
            value: TextEdit::new(
                file.tag
                    .as_ref()
                    .and_then(|tag| tag.version.as_deref())
                    .unwrap_or_default(),
            ),
            file,
        });
    }

    fn save_tag(&mut self) {
        let Some(edit) = &self.actions.edit else {
            return;
        };
        let file = edit.file.clone();
        let tag = edit.value.text.trim().to_owned();
        self.write_action(move |client| async move {
            let result = client.edit_version(&file, &tag).await?;
            Ok(Change::Tag(file.path, result.path))
        });
    }

    pub fn begin_transfer(&mut self, id: &str) {
        let Some(detail) = &self.detail.value else {
            return;
        };
        let Some(file) = detail.files.iter().find(|file| file.id == id) else {
            return;
        };
        let Some(inventory) = detail
            .inventories
            .iter()
            .find(|inventory| inventory.tree == file.tree)
        else {
            return;
        };
        let Some(side) = transfer_side(self, file, inventory) else {
            return;
        };
        let (copy, name) = match side {
            Side::Local => {
                let Some(local) = &file.local else { return };
                let name = file
                    .remote
                    .as_ref()
                    .map_or(local.path.as_str(), |remote| remote.path.as_str());
                (local, basename(name).to_owned())
            }
            Side::Remote => {
                let Some(remote) = &file.remote else { return };
                (
                    remote,
                    format!(
                        "{}/{}/{}/{}",
                        file.tree.wire(),
                        self.kind.wire(),
                        inventory.local_folder,
                        remote.name
                    ),
                )
            }
        };
        self.actions.transfer = Some(Transfer {
            row_id: id.to_owned(),
            side,
            file: copy.clone(),
            inventory: inventory.clone(),
            destination: TextEdit::new(name),
            approved: None,
        });
    }

    fn submit_transfer(&mut self) {
        let Some(transfer) = self
            .actions
            .transfer
            .as_ref()
            .filter(|transfer| transfer.can_submit(self))
        else {
            return;
        };
        let (side, file, inventory) = (
            transfer.side,
            transfer.file.clone(),
            transfer.inventory.clone(),
        );
        let destination = transfer.destination.text.trim().to_owned();
        let replacement = transfer.replacement(self).cloned();
        let kind = self.kind;
        self.write_action(move |client| async move {
            match side {
                Side::Local => client
                    .upload(kind, &inventory, &file, &destination, replacement.as_ref())
                    .await
                    .map(|job| Change::Queued(Some("Upload queued"), job)),
                Side::Remote => client
                    .download(&file, &destination)
                    .await
                    .map(|job| Change::Queued(None, job)),
            }
        });
    }

    pub fn begin_vmaf(&mut self, output: FileCopy) {
        let Some(detail) = &self.detail.value else {
            return;
        };
        let Some(row) = detail.files.iter().find(|file| {
            file.local
                .as_ref()
                .is_some_and(|copy| copy.path == output.path && copy.revision == output.revision)
        }) else {
            return;
        };
        let source = row.source.as_ref();
        let linked = source.and_then(|source| source.path.as_deref());
        let recorded = source.is_some_and(|source| source.kind == "recorded");
        let references: Vec<_> = detail.files.iter().filter(|file| file.tree == Tree::Raw)
            .filter_map(|file| file.local.as_ref())
            .filter(|copy| copy.is_video() && !copy.read_only && (!recorded || linked == Some(copy.path.as_str())))
            .filter(|copy| {
                !matches!(
                    (&output.tag, &copy.tag),
                    (Some(output), Some(raw)) if output.role == "episode" && raw.role == "episode" && output.label != raw.label
                )
            })
            .cloned().collect();
        let selected = references
            .iter()
            .position(|copy| Some(copy.path.as_str()) == linked)
            .or_else(|| (references.len() == 1).then_some(0));
        self.actions.vmaf = Some(Vmaf {
            output,
            references,
            selected,
            full: false,
        });
    }

    fn submit_vmaf(&mut self) {
        let Some(test) = &self.actions.vmaf else {
            return;
        };
        let Some(raw) = test
            .selected
            .and_then(|index| test.references.get(index))
            .cloned()
        else {
            return;
        };
        let (output, full) = (test.output.clone(), test.full);
        self.write_action(move |client| async move {
            client
                .test_vmaf(&raw, &output, full)
                .await
                .map(|job| Change::Queued(Some("VMAF test queued"), job))
        });
    }

    pub fn open_artwork(&mut self, art: &'static str) {
        let Some(project) = &self.project else { return };
        let Some(imdb) = project.title.imdb() else {
            self.notify(
                "Artwork requires a title with an IMDb ID.".into(),
                true,
                None,
            );
            return;
        };
        self.actions.artwork = Some(Artwork {
            folder: project.title.folder.clone(),
            imdb,
            art,
            tmdb: true,
            query: TextEdit::new(project.title.name()),
            gallery: Load::default(),
            matches: Load::default(),
            selected: None,
            images: HashMap::new(),
            thumbnails: HashMap::new(),
            current: None,
            thumbnail_slots: Arc::new(tokio::sync::Semaphore::new(4)),
            status: Load::default(),
            replace: false,
        });
        self.load_artwork_provider(true);
    }

    fn load_artwork_provider(&mut self, tmdb: bool) {
        let Some(artwork) = &mut self.actions.artwork else {
            return;
        };
        self.actions.generation += 1;
        artwork.tmdb = tmdb;
        artwork.selected = None;
        artwork.images.clear();
        artwork.thumbnails.clear();
        artwork.status = Load::default();
        let (generation, kind, art) = (self.actions.generation, self.kind, artwork.art);
        let imdb = artwork.imdb.clone();
        let query = artwork.query.text.trim().to_owned();
        if tmdb {
            artwork.gallery = Load::default();
            artwork.gallery.start();
            self.spawn_request(move |client| async move {
                let (gallery, selection) = tokio::join!(
                    client.tmdb_gallery(kind, &imdb, art),
                    client.artwork_selection(&imdb),
                );
                Update::Action(ActionUpdate::Gallery(generation, gallery, selection))
            });
        } else {
            artwork.matches = Load::default();
            artwork.matches.start();
            self.spawn_request(move |client| async move {
                Update::Action(ActionUpdate::Search(
                    generation,
                    client.omdb_search(kind, &query).await,
                ))
            });
        }
    }

    fn artwork_thumbnail(&mut self, path: String) {
        let Some(artwork) = &mut self.actions.artwork else {
            return;
        };
        if artwork.thumbnails.contains_key(&path) {
            return;
        }
        artwork.thumbnails.insert(path.clone(), None);
        let (generation, art) = (self.actions.generation, artwork.art);
        let slots = artwork.thumbnail_slots.clone();
        let cache = self.image_cache.clone();
        self.spawn_request(move |client| async move {
            let _permit = slots.acquire_owned().await.ok();
            let url = client.gallery_image(art, &path);
            let pixels = load_image(&client, vec![url], (132, 132), &cache).await;
            Update::Action(ActionUpdate::ArtThumbnail(generation, path, pixels))
        });
    }

    fn artwork_preview(&mut self, key: String, omdb_url: Option<Url>) {
        let Some(artwork) = &mut self.actions.artwork else {
            return;
        };
        artwork.selected = Some(key.clone());
        artwork.status = Load::default();
        if artwork.images.contains_key(&key) {
            return;
        }
        let (generation, art) = (self.actions.generation, artwork.art);
        let cache = self.image_cache.clone();
        self.spawn_request(move |client| async move {
            let url = omdb_url.unwrap_or_else(|| client.gallery_image(art, &key));
            let dims = if art == "poster" {
                (400, 600)
            } else {
                (600, 338)
            };
            let pixels = load_image(&client, vec![url], dims, &cache).await;
            Update::Action(ActionUpdate::ArtPreview(generation, key, pixels))
        });
    }

    fn save_artwork(&mut self) {
        let Some(artwork) = &self.actions.artwork else {
            return;
        };
        let Some(selected) = artwork.selected.clone() else {
            return;
        };
        if !artwork.tmdb && selected != artwork.imdb {
            return;
        }
        let (kind, imdb, art) = (self.kind, artwork.imdb.clone(), artwork.art);
        let path = artwork.tmdb.then_some(selected);
        let cache = self.image_cache.clone();
        self.write_action(move |client| async move {
            client
                .save_artwork(kind, &imdb, art, path.as_deref())
                .await?;
            for url in client.saved_artwork_urls(&imdb, art, path.as_deref()) {
                cache.invalidate(&url).await;
            }
            Ok(Change::Artwork)
        });
    }

    fn review_artwork_upload(&mut self) {
        let Some(artwork) = &mut self.actions.artwork else {
            return;
        };
        let (generation, kind, art) = (self.actions.generation, self.kind, artwork.art);
        let folder = artwork.folder.clone();
        artwork.status.start();
        artwork.replace = false;
        self.spawn_request(move |client| async move {
            Update::Action(ActionUpdate::ArtStatus(
                generation,
                client.artwork_status(kind, &folder, art).await,
            ))
        });
    }

    fn submit_artwork(&mut self) {
        let Some(artwork) = &mut self.actions.artwork else {
            return;
        };
        let can_upload = artwork.status.value.as_ref().is_some_and(|status| {
            !artwork.status.pending
                && artwork.status.error.is_none()
                && !status.uploaded
                && (!status.replace || artwork.replace)
                && !status.fingerprint.is_empty()
        });
        if !can_upload || self.actions.busy {
            return;
        }
        let (kind, folder, art) = (self.kind, artwork.folder.clone(), artwork.art);
        let Some(status) = artwork.status.value.take() else {
            return;
        };
        self.write_action(move |client| async move {
            client
                .upload_artwork(kind, &folder, art, &status)
                .await
                .map(|job| Change::Queued(Some("Artwork upload queued"), job))
        });
    }

    pub fn observe_jobs(&mut self, jobs: &[Job]) {
        let baseline = *self
            .actions
            .job_baseline
            .get_or_insert_with(|| jobs.iter().map(|job| job.id).max().unwrap_or(0));
        for job in jobs {
            if (!job.finished || job.id > baseline)
                && !self.actions.completed_jobs.contains(&job.id)
            {
                self.actions.tracked_jobs.insert(job.id);
            }
            if job.finished {
                self.finish_job_notice(job);
            }
        }
        if self.actions.checking_jobs {
            return;
        }
        let missing: Vec<_> = self
            .actions
            .tracked_jobs
            .iter()
            .copied()
            .filter(|id| !jobs.iter().any(|job| job.id == *id))
            .collect();
        if !missing.is_empty() {
            self.actions.checking_jobs = self
                .spawn_request(move |client| async move {
                    let mut jobs = Vec::new();
                    for chunk in missing.chunks(8) {
                        let mut requests = tokio::task::JoinSet::new();
                        for &id in chunk {
                            let client = client.clone();
                            requests.spawn(async move { client.job(id).await });
                        }
                        while let Some(result) = requests.join_next().await {
                            if let Ok(Ok(job)) = result {
                                jobs.push(job);
                            }
                        }
                    }
                    Update::Action(ActionUpdate::Reconciled(jobs))
                })
                .is_some();
        }
    }

    pub fn finish_job_notice(&mut self, job: &Job) {
        if !self.actions.tracked_jobs.remove(&job.id) {
            return;
        }
        self.actions.completed_jobs.insert(job.id);
        let title = self.job_title(job);
        let action = crate::view::job_action(job);
        match job.status.as_str() {
            "completed" => {
                self.notify(format!("Completed {action} · {title}"), false, Some(job.id))
            }
            "failed" => self.notify(format!("Failed {action} · {title}"), true, Some(job.id)),
            _ => {}
        }
        self.refresh_library();
        if let Some(history) = &mut self.history.value {
            match history
                .jobs
                .binary_search_by_key(&std::cmp::Reverse(job.id), |job| std::cmp::Reverse(job.id))
            {
                Ok(index) => history.jobs[index] = job.clone(),
                Err(index) => history.jobs.insert(index, job.clone()),
            }
        }
    }

    pub fn show_history_job(&mut self, id: u64) {
        self.open_queue();
        self.history_open = true;
        self.actions.history_target = Some(id);
        self.actions.history_job = None;
        self.load_history(None);
        self.spawn_request(move |client| async move {
            Update::Action(ActionUpdate::HistoryJob(id, client.job(id).await))
        });
    }

    pub(super) fn poll_actions(&mut self) -> bool {
        let now = Instant::now();
        let before = self.actions.notices.len();
        self.actions
            .notices
            .retain(|notice| notice.expires.is_none_or(|expiry| expiry > now));
        self.actions.notices.len() != before
    }

    pub(super) fn apply_action_update(&mut self, update: ActionUpdate) {
        match update {
            ActionUpdate::Saved(result) => {
                self.actions.busy = false;
                match result {
                    Ok(Change::Tag(old, new)) => {
                        if let Some(info) = self
                            .inspections
                            .iter_mut()
                            .find(|info| info.side == Side::Local && info.copy.path == old)
                        {
                            if let Some(task) = info.request.take() {
                                task.abort();
                            }
                            if self.active_inspection.as_ref() == Some(&info.key) {
                                self.active_inspection = Some(format!("{}:{new}", info.side));
                            }
                            info.key = format!("{}:{new}", info.side);
                            info.copy.path = new;
                            info.copy.revision.clear();
                        }
                        self.close_action_dialogs();
                        self.refresh_library();
                        self.notify("Version tag saved".into(), false, None);
                    }
                    Ok(Change::Queued(message, submission)) => {
                        self.actions.tracked_jobs.extend(submission.job_ids);
                        self.close_action_dialogs();
                        self.invalidate_job_request();
                        self.refresh_jobs();
                        if let Some(message) = message {
                            self.notify(message.into(), false, None);
                        }
                    }
                    Ok(Change::Artwork) => {
                        self.actions.generation += 1;
                        if let Some(artwork) = &mut self.actions.artwork {
                            artwork.current =
                                artwork.tmdb.then(|| artwork.selected.clone()).flatten();
                            artwork.selected = None;
                            artwork.status = Load::default();
                        }
                        self.refresh_saved_artwork();
                        self.notify("Artwork saved".into(), false, None);
                    }
                    Err(error) => {
                        // A failed review must never be reused to retry an uncertain write.
                        self.close_action_dialogs();
                        self.refresh_detail();
                        self.refresh_jobs();
                        self.notify(error, true, None);
                    }
                }
            }
            ActionUpdate::Gallery(generation, result, selection)
                if generation == self.actions.generation =>
            {
                if let Some(artwork) = &mut self.actions.artwork {
                    artwork.gallery.finish(result);
                    if let Ok(selection) = selection {
                        artwork.current = Some(if artwork.art == "poster" {
                            selection.poster
                        } else {
                            selection.thumb
                        });
                    }
                }
            }
            ActionUpdate::Search(generation, result) if generation == self.actions.generation => {
                if let Some(artwork) = &mut self.actions.artwork {
                    artwork.matches.finish(result);
                }
            }
            ActionUpdate::ArtPreview(generation, key, pixels)
                if generation == self.actions.generation =>
            {
                if let Some(artwork) = &mut self.actions.artwork {
                    artwork.images.insert(key, pixels);
                }
            }
            ActionUpdate::ArtThumbnail(generation, key, pixels)
                if generation == self.actions.generation =>
            {
                if let Some(artwork) = &mut self.actions.artwork {
                    artwork.thumbnails.insert(key, pixels);
                }
            }
            ActionUpdate::ArtStatus(generation, result)
                if generation == self.actions.generation =>
            {
                if let Some(artwork) = &mut self.actions.artwork {
                    artwork.status.finish(result);
                }
            }
            ActionUpdate::Reconciled(jobs) => {
                self.actions.checking_jobs = false;
                for job in jobs.iter().filter(|job| job.finished) {
                    self.finish_job_notice(job);
                }
            }
            ActionUpdate::HistoryJob(id, result) if self.actions.history_target == Some(id) => {
                match result {
                    Ok(job) => self.actions.history_job = Some(job),
                    Err(error) => self.notify(error, true, None),
                }
            }
            _ => {}
        }
    }

    pub(super) fn refresh_inspection_copies(&mut self) {
        let Some(detail) = &self.detail.value else {
            return;
        };
        let mut reload = Vec::new();
        for info in &mut self.inspections {
            let copy = detail
                .files
                .iter()
                .filter_map(|file| match info.side {
                    Side::Local => file.local.as_ref(),
                    Side::Remote => file.remote.as_ref(),
                })
                .find(|copy| copy.path == info.copy.path);
            if let Some(copy) = copy {
                if info.copy.revision != copy.revision {
                    info.details = Load::default();
                    reload.push(info.key.clone());
                }
                info.copy = copy.clone();
            }
        }
        for key in reload {
            self.load_inspection(&key, false);
        }
    }

    pub(super) fn remember_verified_copies(&mut self) {
        let Some(detail) = &self.detail.value else {
            return;
        };
        self.actions
            .verified_copies
            .extend(detail.files.iter().filter_map(|file| {
                if !file.check.as_ref()?.verified {
                    return None;
                }
                let (local, remote) = (file.local.as_ref()?, file.remote.as_ref()?);
                Some((
                    (local.path.clone(), remote.path.clone()),
                    (local.revision.clone(), remote.revision.clone()),
                ))
            }));
    }

    pub(super) fn clear_verified_copies(&mut self) {
        self.actions.verified_copies.clear();
    }
}

pub fn tag_control(s: &State, file: &FileCopy) -> El {
    let value = file
        .tag
        .as_ref()
        .and_then(|tag| tag.version.as_deref())
        .unwrap_or("None");
    let file = file.clone();
    row()
        .key("version-tag-display")
        .items_center()
        .gap(8.0)
        .child(muted("Version tag").grow(1.0))
        .child(body(value))
        .child(
            icon_button_box("edit-version", "Edit version tag", &icons::PENCIL)
                .on_press(move |s: &mut State, tx: &mut rune::Tx| {
                    s.begin_tag(file.clone());
                    tx.focus("version-tag", false);
                })
                .help("Edit version tag")
                .disabled(s.offline || s.actions.busy),
        )
}

pub fn render_dialogs(s: &State, layer: &mut Vec<El>) {
    if let Some(transfer) = &s.actions.transfer {
        transfer_dialog(s, transfer, layer);
    }
    if let Some(test) = &s.actions.vmaf {
        vmaf_dialog(s, test, layer);
    }
    if let Some(artwork) = &s.actions.artwork {
        artwork_dialog(s, artwork, layer);
    }
}

pub fn tag_editor(s: &State) -> El {
    let Some(edit) = &s.actions.edit else {
        return el();
    };
    let value = edit.value.text.trim();
    let valid = value.len() <= 100
        && !value.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && !value.contains(" - ")
        && !value.chars().any(char::is_control);
    col()
        .key("version-tag-editor")
        .gap(6.0)
        .child(
            text("Changing the tag renames the local file. Clear the field to remove the tag.")
                .color(theme().text_secondary)
                .wrap(),
        )
        .child(
            search_field(
                "version-tag",
                "Version tag",
                &edit.value,
                |s: &mut State| &mut s.actions.edit.as_mut().expect("tag editor").value,
            )
            .key("version-tag-field")
            .on_key_preview(move |s: &mut State, event, _| match event.key {
                Key::Enter => {
                    if valid {
                        s.save_tag();
                    }
                    true
                }
                Key::Escape => {
                    s.close_action_dialogs();
                    true
                }
                _ => false,
            })
            .disabled(s.actions.busy),
        )
        .children((!valid).then(|| {
            text("Use a short tag without filename separators.")
                .key("version-tag-validation")
                .color(theme().text)
                .wrap()
        }))
        .child(action_buttons(s, "Save", State::save_tag, valid))
}

fn action_buttons(s: &State, label: &'static str, submit: fn(&mut State), enabled: bool) -> El {
    row()
        .gap(8.0)
        .child(el().grow(1.0))
        .child(
            button("close-action", "Cancel", false, State::close_action_dialogs)
                .disabled(s.actions.busy),
        )
        .child(
            button(
                "submit-action",
                if s.actions.busy { "Working…" } else { label },
                true,
                submit,
            )
            .disabled(s.actions.busy || !enabled),
        )
}

fn transfer_dialog(s: &State, transfer: &Transfer, layer: &mut Vec<El>) {
    let upload = transfer.side == Side::Local;
    let title = s
        .project
        .as_ref()
        .map_or("Media file", |project| project.title.name());
    let mut contents = col().padding(16.0).gap(9.0).w_full().child(
        text(title)
            .font(rune::tok::type_::BODY)
            .color(theme().text)
            .wrap(),
    );
    if upload {
        contents = contents
            .child(body(basename(&transfer.file.path)))
            .child(muted(format!(
                "{} · {} · {}",
                transfer.side,
                if transfer.inventory.tree == Tree::Compressed {
                    "Compressed"
                } else {
                    "Raw"
                },
                size(transfer.file.bytes)
            )));
        if let Some(tag) = &transfer.file.tag {
            contents = contents.child(muted(
                [
                    tag.version.clone(),
                    tag.height.map(|height| format!("{height}p")),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · "),
            ));
        }
        contents = contents.child(
            search_field(
                "upload-name",
                "Remote filename",
                &transfer.destination,
                |s: &mut State| {
                    let transfer = s.actions.transfer.as_mut().expect("transfer dialog");
                    transfer.approved = None;
                    &mut transfer.destination
                },
            )
            .on_key_preview(|s: &mut State, event, _| {
                if event.key == Key::Enter {
                    s.submit_transfer();
                    return true;
                }
                false
            })
            .disabled(s.actions.busy),
        );
        if !valid_upload_name(
            transfer.destination.text.trim(),
            basename(&transfer.file.path),
        ) {
            contents = contents.child(muted("Use a filename with the original extension."));
        }
        if let Some(copy) = transfer.replacement(s) {
            let revision = format!("{}:{}", copy.path, copy.revision);
            let approved = transfer.approved.as_ref() == Some(&revision);
            contents = contents
                .child(
                    button(
                        "replace-remote",
                        if approved {
                            "✓ Replace this remote file"
                        } else {
                            "Replace this remote file"
                        },
                        approved,
                        move |s| {
                            if let Some(transfer) = &mut s.actions.transfer {
                                transfer.approved = (!approved).then(|| revision.clone());
                            }
                        },
                    )
                    .disabled(s.actions.busy),
                )
                .child(muted(format!(
                    "Existing: {} · {}",
                    copy.name,
                    size(copy.bytes)
                )));
        }
    } else {
        if let Some(tag) = &transfer.file.tag {
            let label = (!matches!(tag.role.as_str(), "feature" | "title")
                && !tag.label.is_empty())
            .then_some(tag.label.as_str());
            let version = [label, tag.version.as_deref()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
            if !version.is_empty() {
                contents = contents.child(muted(version));
            }
        }
        contents = contents.child(muted("Download this copy to the Local drive?"));
    }
    let enabled = transfer.can_submit(s);
    Dialog::new(
        "transfer-dialog",
        if upload {
            "Upload to Jellyfin"
        } else {
            "Download from Jellyfin"
        },
    )
    .open(true)
    .width(if upload { 520.0 } else { 440.0 })
    .fit()
    .close_button(false)
    .focus_return(format!("transfer-{}", transfer.row_id))
    .on_close(State::close_action_dialogs)
    .on_key(|s: &mut State, event, _| {
        if event.key == Key::Enter {
            s.submit_transfer();
            return true;
        }
        false
    })
    .child(contents.child(action_buttons(
        s,
        if upload { "Upload" } else { "Download" },
        State::submit_transfer,
        enabled,
    )))
    .build(&Kit::neutral(true), layer);
}

fn vmaf_dialog(s: &State, test: &Vmaf, layer: &mut Vec<El>) {
    let mut contents = col()
        .w_full()
        .gap(8.0)
        .child(body(basename(&test.output.path)))
        .child(muted("Choose a local Raw reference"));
    if test.references.is_empty() {
        contents = contents.child(body("No compatible local Raw reference is available."));
    }
    contents = contents
        .child(
            col()
                .gap(4.0)
                .max_h(170.0)
                .scroll(ScrollSpec::default())
                .children(test.references.iter().enumerate().map(|(index, copy)| {
                    button(
                        format!("vmaf-reference-{index}"),
                        basename(&copy.path),
                        test.selected == Some(index),
                        move |s| {
                            if let Some(test) = &mut s.actions.vmaf {
                                test.selected = Some(index);
                            }
                        },
                    )
                    .disabled(s.actions.busy)
                })),
        )
        .child(
            row()
                .gap(6.0)
                .children([("Sample", false), ("Full", true)].map(|(label, full)| {
                    button(
                        format!("vmaf-{label}"),
                        label,
                        test.full == full,
                        move |s| {
                            if let Some(test) = &mut s.actions.vmaf {
                                test.full = full;
                            }
                        },
                    )
                    .disabled(s.actions.busy)
                })),
        );
    Dialog::new("vmaf-dialog", "VMAF test")
        .open(true)
        .width(520.0)
        .fit()
        .close_button(false)
        .on_close(State::close_action_dialogs)
        .child(contents.child(action_buttons(
            s,
            "Test",
            State::submit_vmaf,
            test.selected.is_some(),
        )))
        .build(&Kit::neutral(true), layer);
}

fn artwork_dialog(s: &State, artwork: &Artwork, layer: &mut Vec<El>) {
    let blocked = s.actions.busy || artwork.status.pending;
    let mut contents = col()
        .w_full()
        .gap(8.0)
        .child(
            row()
                .gap(6.0)
                .children(
                    [("Poster", "poster"), ("Thumbnail", "thumb")].map(|(label, art)| {
                        button(format!("art-{art}"), label, artwork.art == art, move |s| {
                            s.open_artwork(art)
                        })
                        .disabled(blocked)
                    }),
                ),
        )
        .child(
            row()
                .gap(6.0)
                .children([("TMDb", true), ("OMDb", false)].map(|(label, tmdb)| {
                    button(
                        format!("art-{label}"),
                        label,
                        artwork.tmdb == tmdb,
                        move |s| s.load_artwork_provider(tmdb),
                    )
                    .disabled(blocked)
                })),
        );
    let mut candidates = col()
        .key("artwork-candidates")
        .w(310.0)
        .gap(5.0)
        .h(190.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default());
    if artwork.tmdb {
        if let Some(status) = crate::view::load_status(&artwork.gallery, "TMDb gallery") {
            candidates = candidates.child(status.key("artwork-load-status"));
        }
        if let Some(images) = &artwork.gallery.value {
            if images.is_empty() {
                candidates = candidates.child(muted("No images available.").key("artwork-empty"));
            }
            candidates = candidates.children(images.chunks(3).map(|images| {
                row()
                    .key(format!("gallery-row-{}", images[0].path))
                    .gap(5.0)
                    .children(images.iter().map(|candidate| {
                        let path = candidate.path.clone();
                        let selected = artwork.selected.as_ref() == Some(&path);
                        let current = artwork.current.as_ref() == Some(&path);
                        let thumb = artwork.thumbnails.get(&path).and_then(Option::as_ref);
                        let thumb_path = path.clone();
                        let dimensions = format!("{} × {}", candidate.width, candidate.height);
                        crate::view::interactive(
                            col()
                                .w(96.0)
                                .padding(4.0)
                                .gap(3.0)
                                .radius(5.0)
                                .key(format!("tmdb-{path}"))
                                .role("button")
                                .focusable(true)
                                .label(format!(
                                    "TMDb artwork {dimensions}{}",
                                    if current { ", current" } else { "" }
                                ))
                                .fill(if selected {
                                    rune::tok::accent(0, true).alpha(0.27)
                                } else {
                                    theme().control_track
                                })
                                .child(image(
                                    thumb,
                                    (88.0, if artwork.art == "poster" { 117.0 } else { 54.0 }),
                                    "TMDb",
                                ))
                                .child(muted(dimensions))
                                .children(current.then(|| muted("Current").key("current-artwork"))),
                        )
                        .on_press(move |s: &mut State| s.artwork_preview(path.clone(), None))
                        .on_visible(move |s: &mut State, visible, tx| {
                            if visible
                                && s.actions
                                    .artwork
                                    .as_ref()
                                    .is_some_and(|art| !art.thumbnails.contains_key(&thumb_path))
                            {
                                s.artwork_thumbnail(thumb_path.clone());
                            } else {
                                tx.live_only();
                            }
                        })
                        .disabled(blocked)
                    }))
            }));
        }
    } else {
        contents = contents.child(
            row()
                .key("omdb-search-controls")
                .gap(8.0)
                .child(
                    search_field(
                        "omdb-query",
                        "Title or IMDb ID",
                        &artwork.query,
                        |s: &mut State| {
                            &mut s.actions.artwork.as_mut().expect("artwork dialog").query
                        },
                    )
                    .grow(1.0)
                    .disabled(blocked),
                )
                .child(
                    button("omdb-search", "Search", false, |s| {
                        s.load_artwork_provider(false)
                    })
                    .disabled(blocked),
                ),
        );
        if artwork.art == "thumb" {
            contents = contents.child(
                muted("OMDb posters are cropped to fill the thumbnail.").key("omdb-thumbnail-note"),
            );
        }
        if let Some(status) = crate::view::load_status(&artwork.matches, "OMDb results") {
            candidates = candidates.child(status.key("artwork-load-status"));
        }
        if let Some(matches) = &artwork.matches.value {
            if matches.is_empty() {
                candidates = candidates.child(muted("No titles found.").key("artwork-empty"));
            }
            candidates = candidates.children(matches.iter().map(|entry| {
                let id = entry.imdb.clone();
                let url = Url::parse(&entry.poster).ok().filter(|url| {
                    url.scheme() == "https"
                        && url.host_str().is_some_and(|host| {
                            host == "m.media-amazon.com" || host == "ia.media-imdb.com"
                        })
                });
                let available = url.is_some();
                button(
                    format!("omdb-{id}"),
                    format!(
                        "{} ({}){}",
                        entry.title,
                        entry.year,
                        if entry.imdb == artwork.imdb {
                            " · This title"
                        } else {
                            ""
                        }
                    ),
                    artwork.selected.as_ref() == Some(&id),
                    move |s| s.artwork_preview(id.clone(), url.clone()),
                )
                .disabled(blocked || !available)
            }));
        }
    }
    let preview = artwork
        .selected
        .as_ref()
        .and_then(|key| artwork.images.get(key))
        .and_then(Option::as_ref)
        .or_else(|| {
            let project = s.project.as_ref()?;
            if artwork.selected.is_some() {
                return None;
            }
            if artwork.art == "poster" {
                project.poster.as_ref()
            } else {
                project.thumb.as_ref()
            }
        });
    let dims = if artwork.art == "poster" {
        (126.0, 189.0)
    } else {
        (310.0, 175.0)
    };
    let caption = match &artwork.selected {
        Some(key) if !artwork.images.contains_key(key) => "Loading preview…",
        Some(_) if preview.is_none() => "Preview unavailable",
        Some(_) => "Preview",
        None if preview.is_some() => "Current artwork",
        None => "Select an image to preview",
    };
    contents = contents.child(
        row()
            .key("artwork-browser")
            .gap(12.0)
            .child(candidates)
            .child(
                col()
                    .gap(4.0)
                    .child(image(preview, dims, caption))
                    .child(muted(caption)),
            ),
    );
    if let Some(status) = &artwork.status.value {
        contents = contents.child(
            muted(if status.uploaded {
                "Already on Jellyfin".to_owned()
            } else {
                format!("Jellyfin: {}", status.destination)
            })
            .key("artwork-upload-status"),
        );
        if status.replace && !status.uploaded {
            contents = contents.child(
                button(
                    "art-replace",
                    "Replace existing artwork",
                    artwork.replace,
                    |s| {
                        if let Some(artwork) = &mut s.actions.artwork {
                            artwork.replace = !artwork.replace;
                        }
                    },
                )
                .disabled(blocked),
            );
        }
    }
    if let Some(error) = &artwork.status.error {
        contents = contents.child(
            text(error)
                .key("artwork-upload-error")
                .color(theme().text)
                .wrap(),
        );
    }
    let can_apply = artwork
        .selected
        .as_ref()
        .is_some_and(|selected| artwork.tmdb || selected == &artwork.imdb);
    let can_upload = artwork.status.value.as_ref().is_some_and(|status| {
        !status.uploaded && (!status.replace || artwork.replace) && !status.fingerprint.is_empty()
    }) && artwork.status.error.is_none();
    Dialog::new("artwork-dialog", "Artwork")
        .open(true)
        .width(690.0)
        .fit()
        .close_button(false)
        .on_close(State::close_action_dialogs)
        .child(
            contents.child(
                row()
                    .key("artwork-actions")
                    .gap(8.0)
                    .child(
                        button(
                            "art-review-upload",
                            "Review Jellyfin upload",
                            false,
                            State::review_artwork_upload,
                        )
                        .disabled(blocked),
                    )
                    .child(
                        button("art-upload", "Upload", true, State::submit_artwork)
                            .disabled(blocked || !can_upload),
                    )
                    .child(el().grow(1.0))
                    .child(
                        button("art-close", "Done", false, State::close_action_dialogs)
                            .disabled(s.actions.busy),
                    )
                    .child(
                        button("art-apply", "Apply", true, State::save_artwork)
                            .disabled(blocked || !can_apply),
                    ),
            ),
        )
        .build(&Kit::neutral(true), layer);
}

pub fn notifications(s: &State) -> Option<El> {
    if s.actions.notices.is_empty() {
        return None;
    }
    Some(
        col()
            .key("notifications")
            .w_full()
            .max_h(120.0)
            .shrink_by(0.0)
            .gap(5.0)
            .scroll(ScrollSpec::default())
            .children(s.actions.notices.iter().rev().map(|notice| {
                let id = notice.id;
                let accent = if notice.error {
                    rune::Color::srgb(0xd15c61)
                } else if notice.job.is_some() {
                    rune::Color::srgb(0x5bab76)
                } else {
                    rune::tok::accent(0, true)
                };
                let mut line = row()
                    .key(format!("notice-{id}"))
                    .items_center()
                    .gap(6.0)
                    .padding(8.0)
                    .radius(8.0)
                    .fill(accent.alpha(0.13))
                    .border(1.0, accent.alpha(0.7))
                    .child(
                        text(&notice.message)
                            .color(theme().text)
                            .wrap()
                            .grow(1.0)
                            .min_w(0.0),
                    );
                if let Some(job) = notice.job {
                    line = line.child(button(
                        format!("notice-job-{id}"),
                        "View",
                        false,
                        move |s| s.show_history_job(job),
                    ));
                }
                line.child(icon_button(
                    format!("notice-close-{id}"),
                    "Dismiss notice",
                    &icons::CLOSE,
                    move |s| {
                        s.actions.notices.retain(|notice| notice.id != id);
                    },
                ))
            })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn artwork_keeps_stable_keys_when_results_and_upload_review_arrive() {
        let mut state = State::new();
        state.fixture_project();
        state.project.as_mut().unwrap().title.folder = "Example [imdbid-tt1234567]".into();
        state.open_artwork("poster");
        let mut app = Runtime::new(state, crate::view::app, (960.0, 700.0), Env::new(true, 1.0));
        app.enable_key_warnings();
        app.frame(0.0);
        let gallery = &mut app.state.actions.artwork.as_mut().unwrap().gallery;
        gallery.finish(Ok((0..9)
            .map(|index| GalleryImage {
                path: format!("/art-{index}.jpg"),
                width: 600,
                height: 900,
            })
            .collect()));
        app.invalidate();
        app.frame(1.0 / 60.0);
        assert!(app.find("gallery-row-/art-0.jpg").is_some());
        assert!(
            app.key_warnings().unwrap().is_empty(),
            "{:?}",
            app.key_warnings()
        );

        app.state
            .actions
            .artwork
            .as_mut()
            .unwrap()
            .status
            .finish(Ok(ArtworkUpload {
                uploaded: false,
                destination: "poster.jpg".into(),
                fingerprint: "demo".into(),
                replace: true,
            }));
        app.invalidate();
        app.frame(1.0 / 60.0);
        assert!(app.find("art-replace").is_some());
        assert!(
            app.key_warnings().unwrap().is_empty(),
            "{:?}",
            app.key_warnings()
        );
    }
}
