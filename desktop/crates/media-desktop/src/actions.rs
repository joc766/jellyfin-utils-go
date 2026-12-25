use crate::platform::TaskBound;
use futures_util::{StreamExt, stream};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

use media_client::{
    ArtworkSelection, ArtworkUpload, CleanupStatus, Client, FileCopy, GalleryImage, Inventory, Job,
    Kind, OmdbMatch, Result, Side, Submission, Title, TitleFile, Tree, Url,
};
use rune::{
    Chord, ChordKey, ChordMod, Color, El, Key, KeyEvent, Mods, Pixels, ScrollSpec, SurfaceFit,
    TextEdit, Tx, col, el, row, text,
};
use rune_kit_core::{
    Badge, Button, ButtonVariant, Callout, Checkbox, Dialog, RadioGroup, RadioItem, Select,
    SelectAppearance, SelectState, Toast, ToastRegion,
};

use super::{Load, State, Update};
use crate::icons;
use crate::library::{image, search_field, text_field};
use crate::posters::load_image;
use crate::view::{body, glyph, icon_button_box, kit, muted, size, theme};

#[derive(Default)]
pub struct Actions {
    pub(crate) busy: bool,
    pub(crate) copy_menu: Option<CopyMenuState>,
    pub(crate) library_menu: Option<LibraryMenuState>,
    pub(crate) delete: Option<Delete>,
    pub(crate) cleanup: Option<Cleanup>,
    pub edit: Option<TagEdit>,
    transfer: Option<Transfer>,
    vmaf: Option<Vmaf>,
    artwork: Option<Artwork>,
    artwork_provider: Option<bool>,
    artwork_picker: SelectState,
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
    ArtStatus(u64, u64, Result<ArtworkUpload>),
    Deleted(Result<()>),
    Cleaned(Result<()>),
    Reconciled(Vec<Job>),
    HistoryJob(u64, Result<Job>),
}

pub(super) enum Change {
    Tag(String, String),
    Queued(Option<&'static str>, Submission),
    Artwork(ArtworkOutcome),
}

pub(super) enum ArtworkOutcome {
    Saved(Option<String>),
    ReplacePending(Option<String>, ArtworkUpload),
    Synced(Option<String>),
    UploadQueued(Option<String>, Submission),
    UploadFailed(Option<String>, Option<ArtworkUpload>, String),
}

pub struct Notice {
    pub id: u64,
    pub message: String,
    pub error: bool,
    pub job: Option<u64>,
    expires: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CopyMenuOrigin {
    Card,
    Inspector,
}

impl CopyMenuOrigin {
    fn wire(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::Inspector => "inspector",
        }
    }
}

#[derive(Clone)]
pub(crate) struct CopyMenuState {
    pub file_id: String,
    pub side: Side,
    pub origin: CopyMenuOrigin,
    pub point: Option<(f32, f32)>,
}

pub(crate) fn copy_actions_trigger_key(
    file_id: &str,
    side: Side,
    origin: CopyMenuOrigin,
) -> String {
    let side = if side == Side::Local {
        "local"
    } else {
        "remote"
    };
    format!(
        "copy-actions-{}-{side}-{}",
        origin.wire(),
        file_id.replace('/', "-")
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeleteBackup {
    Verified,
    Unverified,
    Missing,
    Unavailable,
}

impl DeleteBackup {
    pub(crate) fn verified(self) -> bool {
        self == Self::Verified
    }
}

pub(crate) struct Delete {
    pub side: Side,
    pub copy: FileCopy,
    pub label: String,
    pub backup: DeleteBackup,
    pub acknowledged: bool,
    pub error: Option<String>,
    focus_return: String,
}

#[derive(Clone)]
pub(crate) struct LibraryMenuState {
    pub folder: String,
    pub point: Option<(f32, f32)>,
}

pub(crate) fn library_menu_trigger_key(folder: &str) -> String {
    format!("library-actions-{}", folder.replace('/', "-"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CleanupTarget {
    pub tree: Tree,
    pub path: String,
    pub ignored_files: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CleanupOrigin {
    Project,
    Library,
}

pub(crate) struct Cleanup {
    pub kind: Kind,
    pub folder: String,
    pub label: String,
    pub targets: Vec<CleanupTarget>,
    pub origin: CleanupOrigin,
    pub ignored_open: bool,
    pub error: Option<String>,
    focus_return: String,
}

pub(crate) fn project_cleanup_targets(s: &State) -> Vec<CleanupTarget> {
    if s.detail.stale || s.detail.error.is_some() {
        return Vec::new();
    }
    let Some(detail) = &s.detail.value else {
        return Vec::new();
    };
    detail
        .inventories
        .iter()
        .filter(|inventory| inventory.local_error.is_none())
        .filter_map(|inventory| {
            let cleanup = inventory.cleanup.as_ref()?;
            (cleanup.status == CleanupStatus::Empty && !inventory.local_folder.is_empty()).then(
                || CleanupTarget {
                    tree: inventory.tree,
                    path: format!(
                        "{}/{}/{}",
                        inventory.tree.wire(),
                        s.kind.wire(),
                        inventory.local_folder
                    ),
                    ignored_files: cleanup.ignored_files.clone(),
                },
            )
        })
        .collect()
}

pub(crate) fn title_cleanup_targets(title: &Title, kind: Kind) -> Vec<CleanupTarget> {
    let raw = title
        .raw_cleanup
        .as_ref()
        .filter(|cleanup| cleanup.status == CleanupStatus::Empty)
        .filter(|_| !title.raw_folder.is_empty())
        .map(|cleanup| CleanupTarget {
            tree: Tree::Raw,
            path: format!("raw/{}/{}", kind.wire(), title.raw_folder),
            ignored_files: cleanup.ignored_files.clone(),
        });
    let compressed = title
        .compressed_cleanup
        .as_ref()
        .filter(|cleanup| cleanup.status == CleanupStatus::Empty)
        .filter(|_| !title.compressed_folder.is_empty())
        .map(|cleanup| CleanupTarget {
            tree: Tree::Compressed,
            path: format!("compressed/{}/{}", kind.wire(), title.compressed_folder),
            ignored_files: cleanup.ignored_files.clone(),
        });
    raw.into_iter().chain(compressed).collect()
}

pub(crate) fn title_has_cleanup(title: &Title, kind: Kind) -> bool {
    !title_cleanup_targets(title, kind).is_empty()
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
    current_available: bool,
    status: Load<ArtworkUpload>,
    status_generation: u64,
    replace: bool,
    replace_prompt: bool,
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn reset_artwork_after_save(artwork: &mut Option<Artwork>, path: Option<String>) {
    if let Some(artwork) = artwork {
        artwork.current = path;
        artwork.selected = None;
        artwork.status = Load::default();
        artwork.status_generation += 1;
        artwork.replace = false;
        artwork.replace_prompt = false;
    }
}

fn delete_backup(state: &State, file: &TitleFile, side: Side) -> DeleteBackup {
    let other_side = match side {
        Side::Local => Side::Remote,
        Side::Remote => Side::Local,
    };
    let Some(inventory) = state
        .detail
        .value
        .as_ref()
        .and_then(|detail| detail.inventories.iter().find(|inv| inv.tree == file.tree))
    else {
        return DeleteBackup::Unavailable;
    };
    let unavailable = match other_side {
        Side::Local => inventory.local_error.is_some(),
        Side::Remote => inventory.remote_error.is_some(),
    };
    if unavailable {
        return DeleteBackup::Unavailable;
    }
    let other = match other_side {
        Side::Local => file.local.as_ref(),
        Side::Remote => file.remote.as_ref(),
    };
    if other.is_none() {
        return DeleteBackup::Missing;
    }
    if file
        .check
        .as_ref()
        .is_some_and(|check| check.verified && !check.checking)
    {
        DeleteBackup::Verified
    } else {
        DeleteBackup::Unverified
    }
}

fn artwork_selected_valid(artwork: &Artwork) -> bool {
    artwork
        .selected
        .as_ref()
        .is_some_and(|selected| artwork.tmdb || selected == &artwork.imdb)
}

fn artwork_upload_status(artwork: &Artwork) -> Option<&ArtworkUpload> {
    (!artwork.status.pending)
        .then_some(artwork.status.value.as_ref())
        .flatten()
}

fn artwork_ready_status(artwork: &Artwork) -> Option<&ArtworkUpload> {
    artwork
        .status
        .error
        .is_none()
        .then(|| artwork_upload_status(artwork))
        .flatten()
}

fn artwork_can_submit(artwork: &Artwork, allow_replace: bool) -> bool {
    let Some(status) = artwork_upload_status(artwork) else {
        return false;
    };
    !status.uploaded
        && !status.fingerprint.is_empty()
        && (!status.replace || allow_replace || artwork.replace)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArtworkPrimary {
    None,
    SaveAndUpload,
    Replace,
    Upload,
}

fn artwork_primary_kind(s: &State, artwork: &Artwork) -> ArtworkPrimary {
    if s.actions.busy || artwork.status.pending {
        return ArtworkPrimary::None;
    }
    let selected = artwork_selected_valid(artwork);
    let status = artwork_ready_status(artwork);
    if selected {
        return if status.is_some_and(|status| status.replace && !status.uploaded) {
            ArtworkPrimary::Replace
        } else {
            ArtworkPrimary::SaveAndUpload
        };
    }
    if let Some(status) = artwork_upload_status(artwork) {
        if status.uploaded || status.fingerprint.is_empty() {
            return ArtworkPrimary::None;
        }
        return if status.replace {
            ArtworkPrimary::Replace
        } else {
            ArtworkPrimary::Upload
        };
    }
    ArtworkPrimary::None
}

pub fn transfer_side(state: &State, file: &TitleFile, inventory: &Inventory) -> Option<Side> {
    if state.detail.stale || state.detail.error.is_some() {
        return None;
    }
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
        if state.actions.busy || state.detail.stale || state.detail.error.is_some() {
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
    fn write_action<F>(&mut self, work: impl FnOnce(Client) -> F + TaskBound + 'static)
    where
        F: Future<Output = Result<Change>> + TaskBound + 'static,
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
            self.actions.copy_menu = None;
            self.actions.library_menu = None;
            self.actions.delete = None;
            self.actions.cleanup = None;
            self.actions.edit = None;
            self.actions.transfer = None;
            self.actions.vmaf = None;
            self.actions.artwork = None;
            self.actions.artwork_picker = SelectState::default();
        }
    }

    pub fn open_library_menu(&mut self, folder: String, point: Option<(f32, f32)>) {
        if self.actions.busy || self.actions.delete.is_some() || self.actions.cleanup.is_some() {
            return;
        }
        self.actions.copy_menu = None;
        self.actions.library_menu = Some(LibraryMenuState { folder, point });
    }

    pub fn close_library_menu(&mut self, folder: &str) {
        if self
            .actions
            .library_menu
            .as_ref()
            .is_some_and(|menu| menu.folder == folder)
        {
            self.actions.library_menu = None;
        }
    }

    pub fn open_copy_menu(
        &mut self,
        file_id: &str,
        side: Side,
        origin: CopyMenuOrigin,
        point: Option<(f32, f32)>,
    ) {
        if self.actions.busy || self.actions.delete.is_some() || self.actions.cleanup.is_some() {
            return;
        }
        self.actions.library_menu = None;
        self.actions.copy_menu = Some(CopyMenuState {
            file_id: file_id.to_owned(),
            side,
            origin,
            point,
        });
    }

    pub fn close_copy_menu(&mut self, file_id: &str, side: Side, origin: CopyMenuOrigin) {
        if self.actions.copy_menu.as_ref().is_some_and(|menu| {
            menu.file_id == file_id && menu.side == side && menu.origin == origin
        }) {
            self.actions.copy_menu = None;
        }
    }

    pub fn inspect_copy(&mut self, file_id: &str, side: Side) {
        self.actions.copy_menu = None;
        let (label, copy) = {
            let Some(file) = self
                .detail
                .value
                .as_ref()
                .and_then(|detail| detail.files.iter().find(|file| file.id == file_id))
            else {
                return;
            };
            let Some(copy) = (match side {
                Side::Local => file.local.as_ref(),
                Side::Remote => file.remote.as_ref(),
            })
            .cloned() else {
                return;
            };
            (crate::project::file_label(self, file), copy)
        };
        self.inspect(label, side, copy);
    }

    pub fn begin_delete(&mut self, file_id: &str, side: Side) {
        let origin = self
            .actions
            .copy_menu
            .as_ref()
            .filter(|menu| menu.file_id == file_id && menu.side == side)
            .map_or(CopyMenuOrigin::Card, |menu| menu.origin);
        let focus_return = copy_actions_trigger_key(file_id, side, origin);
        self.actions.copy_menu = None;
        if self.actions.busy || self.actions.delete.is_some() || self.actions.cleanup.is_some() {
            return;
        }
        if self.offline || !self.comparison_current(&[side]) {
            self.notify(
                "Refresh this file’s inventory before deleting.".into(),
                true,
                None,
            );
            return;
        }
        let Some((copy, backup, label)) = ({
            let Some(file) = self
                .detail
                .value
                .as_ref()
                .and_then(|detail| detail.files.iter().find(|file| file.id == file_id))
            else {
                return;
            };
            let busy = [Side::Local, Side::Remote]
                .into_iter()
                .any(|job_side| !crate::project::file_jobs(self, file, job_side).is_empty());
            if busy {
                self.notify(
                    "Wait for this file’s active job to finish before deleting it.".into(),
                    true,
                    None,
                );
                return;
            }
            let Some(copy) = (match side {
                Side::Local => file.local.as_ref(),
                Side::Remote => file.remote.as_ref(),
            })
            .cloned() else {
                return;
            };
            Some((
                copy,
                delete_backup(self, file, side),
                crate::project::file_label(self, file),
            ))
        }) else {
            return;
        };
        self.actions.delete = Some(Delete {
            side,
            copy,
            label,
            backup,
            acknowledged: false,
            error: None,
            focus_return,
        });
    }

    pub fn toggle_delete_ack(&mut self) {
        if !self.actions.busy
            && let Some(delete) = &mut self.actions.delete
        {
            delete.acknowledged = !delete.acknowledged;
        }
    }

    pub fn cancel_delete(&mut self) {
        if !self.actions.busy {
            self.actions.delete = None;
        }
    }

    pub fn confirm_delete(&mut self) {
        let Some(delete) = self.actions.delete.as_ref() else {
            return;
        };
        if self.offline
            || self.actions.busy
            || delete.error.is_some()
            || !self.comparison_current(&[Side::Local, Side::Remote])
            || (!delete.backup.verified() && !delete.acknowledged)
        {
            return;
        }
        let (side, copy) = (delete.side, delete.copy.clone());
        if !self
            .detail
            .value
            .iter()
            .flat_map(|detail| &detail.files)
            .any(|file| {
                let current = match side {
                    Side::Local => &file.local,
                    Side::Remote => &file.remote,
                };
                current.as_ref().is_some_and(|current| {
                    current.path == copy.path && current.revision == copy.revision
                }) && (delete.acknowledged || delete_backup(self, file, side).verified())
                    && [Side::Local, Side::Remote]
                        .into_iter()
                        .all(|side| crate::project::file_jobs(self, file, side).is_empty())
            })
        {
            if let Some(delete) = &mut self.actions.delete {
                delete.error = Some("File comparison changed. Refresh before deleting.".into());
            }
            return;
        }
        self.actions.busy = self
            .spawn_request(move |client| async move {
                Update::Action(ActionUpdate::Deleted(client.delete_file(side, &copy).await))
            })
            .is_some();
    }

    pub fn refresh_after_delete_error(&mut self) {
        if self.actions.busy {
            return;
        }
        self.actions.delete = None;
        self.retry_detail();
    }

    pub fn begin_cleanup_project(&mut self) {
        if self.actions.busy || self.actions.cleanup.is_some() || self.actions.delete.is_some() {
            return;
        }
        if self.offline {
            self.notify(
                "Connect to the media server before removing folders.".into(),
                true,
                None,
            );
            return;
        }
        let Some(project) = &self.project else {
            return;
        };
        let title = project.title.clone();
        let kind = self.kind;
        let targets = project_cleanup_targets(self);
        if targets.is_empty() {
            return;
        }
        if self.active_title_job(&title, kind).is_some() {
            self.notify(
                "Wait for this title’s active job to finish before removing folders.".into(),
                true,
                None,
            );
            return;
        }
        let label = self
            .movie(&title)
            .map_or_else(|| title.name().to_owned(), |movie| movie.title.clone());
        self.actions.copy_menu = None;
        self.actions.cleanup = Some(Cleanup {
            kind,
            folder: title.folder,
            label,
            targets,
            origin: CleanupOrigin::Project,
            ignored_open: false,
            error: None,
            focus_return: "cleanup-folders".into(),
        });
    }

    pub fn begin_cleanup_title(&mut self, title: &Title) {
        if self.actions.busy || self.actions.cleanup.is_some() || self.actions.delete.is_some() {
            return;
        }
        self.actions.library_menu = None;
        if self.offline || !self.shelf_current(Side::Local) {
            self.notify(
                "Connect to the media server before removing folders.".into(),
                true,
                None,
            );
            return;
        }
        let kind = self.kind;
        let targets = title_cleanup_targets(title, kind);
        if targets.is_empty() {
            return;
        }
        if self.active_title_job(title, kind).is_some() {
            self.notify(
                "Wait for this title’s active job to finish before removing folders.".into(),
                true,
                None,
            );
            return;
        }
        let label = self
            .movie(title)
            .map_or_else(|| title.name().to_owned(), |movie| movie.title.clone());
        let focus_return = library_menu_trigger_key(&title.folder);
        self.actions.cleanup = Some(Cleanup {
            kind,
            folder: title.folder.clone(),
            label,
            targets,
            origin: CleanupOrigin::Library,
            ignored_open: false,
            error: None,
            focus_return,
        });
    }

    pub fn toggle_cleanup_details(&mut self) {
        if !self.actions.busy
            && let Some(cleanup) = &mut self.actions.cleanup
        {
            cleanup.ignored_open = !cleanup.ignored_open;
        }
    }

    pub fn cancel_cleanup(&mut self) {
        if !self.actions.busy {
            self.actions.cleanup = None;
        }
    }

    pub fn confirm_cleanup(&mut self) {
        let Some(cleanup) = self.actions.cleanup.as_ref() else {
            return;
        };
        if self.offline
            || self.actions.busy
            || cleanup.error.is_some()
            || cleanup.targets.is_empty()
        {
            return;
        }
        let current = match cleanup.origin {
            CleanupOrigin::Project => {
                let Some(project) = &self.project else {
                    return;
                };
                if self
                    .active_title_job(&project.title, cleanup.kind)
                    .is_some()
                {
                    Vec::new()
                } else {
                    project_cleanup_targets(self)
                }
            }
            CleanupOrigin::Library if self.shelf_current(Side::Local) => self
                .shelf(Side::Local)
                .titles
                .value
                .iter()
                .flatten()
                .find(|title| title.folder == cleanup.folder)
                .filter(|title| self.active_title_job(title, cleanup.kind).is_none())
                .map_or_else(Vec::new, |title| title_cleanup_targets(title, cleanup.kind)),
            CleanupOrigin::Library => Vec::new(),
        };
        if current.is_empty() || current != cleanup.targets {
            if let Some(cleanup) = &mut self.actions.cleanup {
                cleanup.error =
                    Some("The local folders or queue changed. Refresh before trying again.".into());
            }
            return;
        }
        let (kind, folder, trees) = (
            cleanup.kind,
            cleanup.folder.clone(),
            cleanup
                .targets
                .iter()
                .map(|target| target.tree)
                .collect::<Vec<_>>(),
        );
        self.actions.busy = self
            .spawn_request(move |client| async move {
                Update::Action(ActionUpdate::Cleaned(
                    client.remove_empty_folders(kind, &folder, &trees).await,
                ))
            })
            .is_some();
    }

    pub fn refresh_after_cleanup_error(&mut self) {
        if self.actions.busy {
            return;
        }
        self.actions.cleanup = None;
        self.reload_library();
        self.retry_detail();
    }

    fn cleanup_keeps_project(&self, cleanup: &Cleanup) -> bool {
        if cleanup.origin != CleanupOrigin::Project || self.project.is_none() {
            return true;
        }
        let Some(detail) = &self.detail.value else {
            return true;
        };
        if detail.inventories.is_empty() {
            return true;
        }
        let targeted = |tree| cleanup.targets.iter().any(|target| target.tree == tree);
        detail.inventories.iter().any(|inventory| {
            let local_remains = !targeted(inventory.tree)
                && (inventory.local_present
                    || inventory.cleanup.as_ref().is_some_and(|c| {
                        matches!(
                            c.status,
                            CleanupStatus::Occupied
                                | CleanupStatus::Busy
                                | CleanupStatus::Unavailable
                        )
                    }));
            local_remains || inventory.remote_present || inventory.remote_error.is_some()
        }) || detail
            .files
            .iter()
            .any(|file| file.remote.is_some() || (file.local.is_some() && !targeted(file.tree)))
    }

    pub fn begin_tag(&mut self, file: FileCopy) {
        if !self.comparison_current(&[Side::Local]) {
            return;
        }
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
        if !self.comparison_current(&[Side::Local]) {
            return;
        }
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
        self.actions.copy_menu = None;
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
        if !self.comparison_current(&[Side::Local]) {
            return;
        }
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
        if !self.comparison_current(&[Side::Local]) {
            return;
        }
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
        let tmdb = self.actions.artwork_provider.unwrap_or(true);
        self.actions.artwork_picker = SelectState::default();
        self.actions.artwork = Some(Artwork {
            folder: project.title.folder.clone(),
            imdb,
            art,
            tmdb,
            query: TextEdit::new(project.title.name()),
            gallery: Load::default(),
            matches: Load::default(),
            selected: None,
            images: HashMap::new(),
            thumbnails: HashMap::new(),
            current: None,
            current_available: false,
            thumbnail_slots: Arc::new(tokio::sync::Semaphore::new(4)),
            status: Load::default(),
            status_generation: 0,
            replace: false,
            replace_prompt: false,
        });
        self.load_artwork_provider(tmdb);
    }

    fn load_artwork_provider(&mut self, tmdb: bool) {
        let Some(artwork) = &mut self.actions.artwork else {
            return;
        };
        self.actions.generation += 1;
        self.actions.artwork_provider = Some(tmdb);
        artwork.tmdb = tmdb;
        artwork.selected = None;
        artwork.images.clear();
        artwork.thumbnails.clear();
        artwork.status = Load::default();
        artwork.status_generation += 1;
        artwork.replace = false;
        artwork.replace_prompt = false;
        let (generation, kind, art) = (self.actions.generation, self.kind, artwork.art);
        let has_current = artwork.current_available;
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
        if has_current {
            self.review_artwork_upload();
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
            let dims = if art == "poster" {
                (240, 360)
            } else {
                (480, 270)
            };
            let pixels = load_image(&client, vec![url], dims, &cache).await;
            Update::Action(ActionUpdate::ArtThumbnail(generation, path, pixels))
        });
    }

    fn artwork_preview(&mut self, key: String, omdb_url: Option<Url>) {
        let Some(artwork) = &mut self.actions.artwork else {
            return;
        };
        artwork.selected = Some(key.clone());
        artwork.status = Load::default();
        artwork.status_generation += 1;
        artwork.replace = false;
        artwork.replace_prompt = false;
        if artwork.images.contains_key(&key) {
            return;
        }
        let (generation, art) = (self.actions.generation, artwork.art);
        #[cfg(target_arch = "wasm32")]
        let kind = self.kind;
        let cache = self.image_cache.clone();
        self.spawn_request(move |client| async move {
            #[cfg(target_arch = "wasm32")]
            let omdb_url = omdb_url.map(|_| client.omdb_artwork(kind, &key));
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
        if self.actions.busy {
            return;
        }
        let Some(artwork) = &self.actions.artwork else {
            return;
        };
        if !artwork_selected_valid(artwork) {
            return;
        }
        let Some(selected) = artwork.selected.clone() else {
            return;
        };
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
            Ok(Change::Artwork(ArtworkOutcome::Saved(path)))
        });
    }

    fn save_and_upload_artwork(&mut self) {
        if self.actions.busy {
            return;
        }
        let Some(artwork) = &self.actions.artwork else {
            return;
        };
        if !artwork_selected_valid(artwork) {
            return;
        }
        let Some(selected) = artwork.selected.clone() else {
            return;
        };
        let (kind, imdb, art, folder) = (
            self.kind,
            artwork.imdb.clone(),
            artwork.art,
            artwork.folder.clone(),
        );
        let path = artwork.tmdb.then_some(selected);
        let cache = self.image_cache.clone();
        self.write_action(move |client| async move {
            client
                .save_artwork(kind, &imdb, art, path.as_deref())
                .await?;
            for url in client.saved_artwork_urls(&imdb, art, path.as_deref()) {
                cache.invalidate(&url).await;
            }
            let status = match client.artwork_status(kind, &folder, art).await {
                Ok(status) => status,
                Err(error) => {
                    return Ok(Change::Artwork(ArtworkOutcome::UploadFailed(
                        path, None, error,
                    )));
                }
            };
            if status.uploaded {
                return Ok(Change::Artwork(ArtworkOutcome::Synced(path)));
            }
            if status.replace {
                return Ok(Change::Artwork(ArtworkOutcome::ReplacePending(
                    path, status,
                )));
            }
            if status.fingerprint.is_empty() {
                return Ok(Change::Artwork(ArtworkOutcome::UploadFailed(
                    path,
                    None,
                    "Could not prepare the Jellyfin upload.".into(),
                )));
            }
            match client.upload_artwork(kind, &folder, art, &status).await {
                Ok(submission) => Ok(Change::Artwork(ArtworkOutcome::UploadQueued(
                    path, submission,
                ))),
                Err(error) => Ok(Change::Artwork(ArtworkOutcome::UploadFailed(
                    path,
                    Some(status),
                    error,
                ))),
            }
        });
    }

    pub fn review_artwork_upload(&mut self) {
        let Some(artwork) = &mut self.actions.artwork else {
            return;
        };
        let (generation, kind, art) = (self.actions.generation, self.kind, artwork.art);
        let folder = artwork.folder.clone();
        artwork.status = Load::default();
        artwork.status.start();
        artwork.status_generation += 1;
        let status_generation = artwork.status_generation;
        artwork.replace = false;
        artwork.replace_prompt = false;
        let request = self.spawn_request(move |client| async move {
            Update::Action(ActionUpdate::ArtStatus(
                generation,
                status_generation,
                client.artwork_status(kind, &folder, art).await,
            ))
        });
        if request.is_none()
            && let Some(artwork) = &mut self.actions.artwork
        {
            artwork.status.pending = false;
        }
    }

    fn prompt_replace_artwork(&mut self) {
        let Some(artwork) = &mut self.actions.artwork else {
            return;
        };
        if artwork_can_submit(artwork, true) {
            artwork.replace_prompt = true;
        }
    }

    pub fn dismiss_artwork_replace(&mut self) {
        if let Some(artwork) = &mut self.actions.artwork {
            artwork.replace_prompt = false;
        }
    }

    fn confirm_replace_artwork(&mut self) {
        let Some(artwork) = &mut self.actions.artwork else {
            return;
        };
        artwork.replace_prompt = false;
        if !artwork_can_submit(artwork, true) {
            return;
        }
        artwork.replace = true;
        self.submit_artwork();
    }

    fn submit_artwork(&mut self) {
        if self.actions.busy {
            return;
        }
        let Some(artwork) = &mut self.actions.artwork else {
            return;
        };
        if !artwork_can_submit(artwork, false) {
            return;
        }
        let (kind, folder, art) = (self.kind, artwork.folder.clone(), artwork.art);
        let Some(status) = artwork.status.value.take() else {
            return;
        };
        let current = artwork.current.clone();
        self.write_action(move |client| async move {
            match client.upload_artwork(kind, &folder, art, &status).await {
                Ok(job) => Ok(Change::Artwork(ArtworkOutcome::UploadQueued(current, job))),
                Err(error) => Ok(Change::Artwork(ArtworkOutcome::UploadFailed(
                    current,
                    Some(status),
                    error,
                ))),
            }
        });
    }

    pub fn artwork_primary_action(&mut self) {
        let Some(kind) = self
            .actions
            .artwork
            .as_ref()
            .map(|artwork| artwork_primary_kind(self, artwork))
        else {
            return;
        };
        match kind {
            ArtworkPrimary::SaveAndUpload => self.save_and_upload_artwork(),
            ArtworkPrimary::Replace => self.prompt_replace_artwork(),
            ArtworkPrimary::Upload => self.submit_artwork(),
            ArtworkPrimary::None => {}
        }
    }

    fn move_artwork_selection(&mut self, delta: isize) {
        let Some(artwork) = &self.actions.artwork else {
            return;
        };
        if !artwork.tmdb || self.actions.busy || artwork.status.pending {
            return;
        }
        let Some(images) = artwork.gallery.value.as_ref() else {
            return;
        };
        if images.is_empty() {
            return;
        }
        let current = artwork
            .selected
            .as_ref()
            .and_then(|selected| images.iter().position(|image| &image.path == selected));
        let next = match current {
            Some(index) => (index as isize + delta).clamp(0, images.len() as isize - 1) as usize,
            None if delta < 0 => images.len() - 1,
            None => 0,
        };
        let path = images[next].path.clone();
        self.artwork_preview(path, None);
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
                    let jobs = stream::iter(missing.into_iter().map(move |id| {
                        let client = client.clone();
                        async move { client.job(id).await }
                    }))
                    .buffer_unordered(8)
                    .filter_map(|result| async move { result.ok() })
                    .collect()
                    .await;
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
        self.refresh_after_job(job);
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
                        self.refresh_changed_library();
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
                    Ok(Change::Artwork(outcome)) => match outcome {
                        ArtworkOutcome::Saved(path) => {
                            reset_artwork_after_save(&mut self.actions.artwork, path);
                            self.actions.generation += 1;
                            self.close_action_dialogs();
                            self.refresh_saved_artwork();
                            self.notify("Artwork saved".into(), false, None);
                        }
                        ArtworkOutcome::ReplacePending(path, status) => {
                            if let Some(artwork) = &mut self.actions.artwork {
                                artwork.current = path;
                                artwork.status = Load::default();
                                artwork.status.value = Some(status);
                                artwork.status_generation += 1;
                                artwork.replace = false;
                                artwork.replace_prompt = true;
                            }
                            self.refresh_saved_artwork();
                        }
                        ArtworkOutcome::Synced(path) => {
                            reset_artwork_after_save(&mut self.actions.artwork, path);
                            self.actions.generation += 1;
                            self.close_action_dialogs();
                            self.refresh_saved_artwork();
                            self.notify("Artwork saved · already on Jellyfin".into(), false, None);
                        }
                        ArtworkOutcome::UploadQueued(path, submission) => {
                            reset_artwork_after_save(&mut self.actions.artwork, path);
                            self.actions.tracked_jobs.extend(submission.job_ids);
                            self.actions.generation += 1;
                            self.close_action_dialogs();
                            self.refresh_saved_artwork();
                            self.invalidate_job_request();
                            self.refresh_jobs();
                            self.notify("Artwork upload queued".into(), false, None);
                        }
                        ArtworkOutcome::UploadFailed(path, status, error) => {
                            if let Some(artwork) = &mut self.actions.artwork {
                                artwork.current = path;
                                artwork.selected = None;
                                artwork.status = Load::default();
                                artwork.status.value = status;
                                artwork.status.error = Some(error.clone());
                                artwork.status_generation += 1;
                                artwork.replace = false;
                                artwork.replace_prompt = false;
                            }
                            self.notify(error, true, None);
                            self.refresh_saved_artwork();
                        }
                    },
                    Err(error) => {
                        // A failed review must never be reused to retry an uncertain write.
                        self.close_action_dialogs();
                        self.refresh_changed_library();
                        self.invalidate_job_request();
                        self.refresh_jobs();
                        self.notify(error, true, None);
                    }
                }
            }
            ActionUpdate::Gallery(generation, result, selection)
                if generation == self.actions.generation =>
            {
                let mut review = false;
                if let Some(artwork) = &mut self.actions.artwork {
                    artwork.gallery.finish(result);
                    if let Ok(selection) = selection {
                        artwork.current_available = if artwork.art == "poster" {
                            selection.has_poster
                        } else {
                            selection.has_thumb
                        };
                        artwork.current = Some(if artwork.art == "poster" {
                            selection.poster
                        } else {
                            selection.thumb
                        });
                    }
                    review = artwork.current_available && artwork.selected.is_none();
                }
                if review {
                    self.review_artwork_upload();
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
            ActionUpdate::ArtStatus(generation, status_generation, result)
                if generation == self.actions.generation =>
            {
                if let Some(artwork) = &mut self.actions.artwork
                    && artwork.status_generation == status_generation
                {
                    artwork.status.finish(result);
                }
            }
            ActionUpdate::Deleted(result) => {
                self.actions.busy = false;
                match result {
                    Ok(()) => {
                        let Some(delete) = self.actions.delete.take() else {
                            return;
                        };
                        let key = format!("{}:{}", delete.side, delete.copy.path);
                        self.close_inspection(&key);
                        self.apply_deleted_copy(delete.side, &delete.copy.path);
                        self.refresh_changed_library();
                        let location = if delete.side == Side::Local {
                            "local file"
                        } else {
                            "from Jellyfin"
                        };
                        self.notify(
                            format!("Deleted {location} · {}", delete.label),
                            false,
                            None,
                        );
                    }
                    Err(error) => {
                        self.refresh_changed_library();
                        if let Some(delete) = &mut self.actions.delete {
                            delete.error = Some(error);
                        }
                    }
                }
            }
            ActionUpdate::Cleaned(result) => {
                self.actions.busy = false;
                match result {
                    Ok(()) => {
                        let Some(cleanup) = self.actions.cleanup.take() else {
                            return;
                        };
                        let count = cleanup.targets.len();
                        let keep_project = self.cleanup_keeps_project(&cleanup);
                        if cleanup.origin == CleanupOrigin::Project && !keep_project {
                            self.close_project();
                        }
                        self.refresh_changed_library();
                        let message = if count == 1 {
                            "Removed empty local folder".to_owned()
                        } else {
                            format!("Removed {count} empty local folders")
                        };
                        self.notify(format!("{message} · {}", cleanup.label), false, None);
                    }
                    Err(error) => {
                        self.refresh_changed_library();
                        if let Some(cleanup) = &mut self.actions.cleanup {
                            cleanup.error = Some(error);
                        }
                    }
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

    fn apply_deleted_copy(&mut self, side: Side, path: &str) {
        let Some(detail) = &mut self.detail.value else {
            return;
        };
        for file in &mut detail.files {
            let copy = match side {
                Side::Local => &mut file.local,
                Side::Remote => &mut file.remote,
            };
            if copy.as_ref().is_some_and(|copy| copy.path == path) {
                *copy = None;
            }
        }
        detail
            .files
            .retain(|file| file.local.is_some() || file.remote.is_some());
    }

    pub(super) fn refresh_inspection_copies(&mut self) {
        let Some(detail) = &self.detail.value else {
            return;
        };
        let mut reload = Vec::new();
        let mut closed = Vec::new();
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
            } else if detail.inventories.iter().any(|inventory| {
                info.copy
                    .path
                    .starts_with(&format!("{}/", inventory.tree.wire()))
                    && match info.side {
                        Side::Local => inventory.local_error.is_none(),
                        Side::Remote => inventory.remote_error.is_none(),
                    }
            }) {
                closed.push(info.key.clone());
            } else {
                info.details.stale = true;
            }
        }
        for key in reload {
            self.load_inspection(&key, false);
        }
        for key in closed {
            self.close_inspection(&key);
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
            icon_button_box("Edit version tag", &icons::PENCIL)
                .disabled(!s.comparison_current(&[Side::Local]))
                .on_press(move |s: &mut State, tx: &mut rune::Tx| {
                    s.begin_tag(file.clone());
                    tx.focus("version-tag", false);
                })
                .disabled(s.offline || s.actions.busy)
                .build(kit())
                .key("edit-version"),
        )
}

pub fn render_dialogs(s: &State, compact: bool, window_width: f32, layer: &mut Vec<El>) {
    if let Some(transfer) = &s.actions.transfer {
        transfer_dialog(s, transfer, layer);
    }
    if let Some(test) = &s.actions.vmaf {
        vmaf_dialog(s, test, layer);
    }
    if let Some(artwork) = &s.actions.artwork {
        artwork_dialog(s, artwork, compact, window_width, layer);
        if artwork.replace_prompt {
            replace_artwork_dialog(artwork, layer);
        }
    }
    if let Some(cleanup) = &s.actions.cleanup {
        cleanup_dialog(s, cleanup, layer);
    }
    if let Some(delete) = &s.actions.delete {
        delete_dialog(s, delete, layer);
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
            text_field(
                "version-tag",
                "Version tag",
                &edit.value,
                s.actions.busy,
                |s: &mut State| &mut s.actions.edit.as_mut().expect("tag editor").value,
            )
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
            }),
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
    let busy = s.actions.busy;
    row()
        .key("action-buttons")
        .gap(8.0)
        .items_center()
        .child(el().grow(1.0))
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Neutral)
                .disabled(busy)
                .on_press(State::close_action_dialogs)
                .build(kit())
                .key("close-action"),
        )
        .child(
            Button::new(if busy { "Working…" } else { label })
                .variant(if busy {
                    ButtonVariant::Loading
                } else {
                    ButtonVariant::Submit
                })
                .disabled(busy || !enabled)
                .on_press(submit)
                .build(kit())
                .key("submit-action"),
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
            text_field(
                "upload-name",
                "Remote filename",
                &transfer.destination,
                s.actions.busy,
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
            }),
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
                    Checkbox::new(approved)
                        .label("Replace this remote file")
                        .on_toggle({
                            let revision = revision.clone();
                            move |s: &mut State| {
                                if let Some(transfer) = &mut s.actions.transfer {
                                    transfer.approved =
                                        if transfer.approved.as_ref() == Some(&revision) {
                                            None
                                        } else {
                                            Some(revision.clone())
                                        };
                                }
                            }
                        })
                        .disabled(s.actions.busy)
                        .build(kit())
                        .key("replace-remote"),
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
    .build(kit(), layer);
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
    let references = test
        .references
        .iter()
        .enumerate()
        .fold(
            RadioGroup::new().label("Local Raw reference"),
            |group, (index, copy)| {
                let label = basename(&copy.path).to_owned();
                group.item(
                    RadioItem::new(label, test.selected == Some(index))
                        .key(format!("vmaf-reference-{index}"))
                        .on_select(move |s: &mut State| {
                            if let Some(test) = &mut s.actions.vmaf {
                                test.selected = Some(index);
                            }
                        }),
                )
            },
        )
        .disabled(s.actions.busy)
        .key("vmaf-references")
        .build(kit());
    let full = test.full;
    let scope = crate::view::segmented_control(&["Sample", "Full"], Some(usize::from(full)))
        .key("vmaf-scope")
        .label("VMAF test length")
        .segment_key(0, "vmaf-Sample")
        .segment_key(1, "vmaf-Full")
        .width(Some(220.0))
        .aria_disabled(s.actions.busy)
        .on_pick(move |s: &mut State, index, _| {
            if let Some(test) = &mut s.actions.vmaf {
                test.full = index == 1;
            }
        })
        .build(crate::view::segmented_kit());
    contents = contents
        .child(
            col()
                .key("vmaf-reference-list")
                .gap(6.0)
                .max_h(210.0)
                .scroll(ScrollSpec::default())
                .child(references),
        )
        .child(scope);
    Dialog::new("vmaf-dialog", "VMAF test")
        .open(true)
        .width(520.0)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .close_button(false)
        .on_close(State::close_action_dialogs)
        .child(contents)
        .footer(action_buttons(
            s,
            "Test",
            State::submit_vmaf,
            test.selected.is_some(),
        ))
        .build(kit(), layer);
}

const SAVE_ARTWORK_SHORTCUT: Chord = Chord::new(ChordKey::Char('s')).with(ChordMod::Primary);
const UPLOAD_ARTWORK_SHORTCUT: Chord = Chord::new(ChordKey::Enter).with(ChordMod::Primary);
const FOCUS_ARTWORK_SEARCH_SHORTCUT: Chord =
    Chord::new(ChordKey::Char('f')).with(ChordMod::Primary);
const ARTWORK_POSTER_COLUMNS: usize = 4;
const ARTWORK_THUMB_COLUMNS: usize = 2;

fn omdb_poster_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    (url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|host| host == "m.media-amazon.com" || host == "ia.media-imdb.com"))
    .then_some(url)
}

fn artwork_thumbnail_image(pixels: Option<&Pixels>, label: &str, ratio: f32) -> El {
    let panel = el()
        .w_full()
        .aspect_ratio(ratio)
        .radius(6.0)
        .fill(theme().bg);
    if let Some(pixels) = pixels {
        panel
            .role("img")
            .label(label.to_owned())
            .pixels_fit(pixels, SurfaceFit::Fit)
    } else {
        panel.center().child(muted(label))
    }
}

fn artwork_dialog_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if SAVE_ARTWORK_SHORTCUT.matches_tx(event, tx) {
        s.save_artwork();
        return true;
    }
    if UPLOAD_ARTWORK_SHORTCUT.matches_tx(event, tx) {
        s.artwork_primary_action();
        return true;
    }
    if FOCUS_ARTWORK_SEARCH_SHORTCUT.matches_tx(event, tx) {
        if s.actions
            .artwork
            .as_ref()
            .is_some_and(|artwork| !artwork.tmdb)
        {
            tx.focus("omdb-query", true);
            return true;
        }
        return false;
    }
    if event.mods == Mods::NONE {
        let navigation = s.actions.artwork.as_ref().and_then(|artwork| {
            if !artwork.tmdb {
                return None;
            }
            let columns = if artwork.art == "poster" {
                ARTWORK_POSTER_COLUMNS
            } else {
                ARTWORK_THUMB_COLUMNS
            } as isize;
            match event.key {
                Key::Left => Some(-1),
                Key::Right => Some(1),
                Key::Up => Some(-columns),
                Key::Down => Some(columns),
                _ => None,
            }
        });
        if let Some(delta) = navigation {
            s.move_artwork_selection(delta);
            return true;
        }
    }
    false
}

fn artwork_gallery_tile(
    artwork: &Artwork,
    candidate: &GalleryImage,
    blocked: bool,
    cell_w: f32,
    cell_h: f32,
    ratio: f32,
    accent: Color,
) -> El {
    let path = candidate.path.clone();
    let thumb_path = path.clone();
    let selected = artwork.selected.as_ref() == Some(&path);
    let current = artwork.current.as_ref() == Some(&path);
    let thumb = artwork.thumbnails.get(&path).and_then(Option::as_ref);
    let dimensions = format!("{} × {}", candidate.width, candidate.height);
    let mut meta = col()
        .w_full()
        .gap(4.0)
        .items_start()
        .child(muted(dimensions.clone()));
    if selected {
        meta = meta.child(
            Badge::new("Selected")
                .icon(&icons::CHECK)
                .fill(accent)
                .color(Color::WHITE)
                .border_color(Color::TRANSPARENT)
                .build(kit()),
        );
    } else if current {
        meta = meta.child(Badge::new("Current").build(kit()));
    }
    crate::view::interactive(
        col()
            .key(format!("tmdb-{path}"))
            .role("button")
            .label(format!(
                "TMDb artwork {dimensions}{}",
                if current { ", current" } else { "" }
            ))
            .focusable(true)
            .size(cell_w, cell_h)
            .padding(5.0)
            .gap(5.0)
            .radius(8.0)
            .border(2.0, if selected { accent } else { Color::TRANSPARENT })
            .fill(if selected {
                accent.alpha(0.12)
            } else {
                theme().control_track
            })
            .child(artwork_thumbnail_image(thumb, "TMDb", ratio))
            .child(meta),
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
}

fn artwork_dialog(
    s: &State,
    artwork: &Artwork,
    compact: bool,
    window_width: f32,
    layer: &mut Vec<El>,
) {
    let blocked = s.actions.busy || artwork.status.pending;
    let title = if artwork.art == "poster" {
        "Change poster"
    } else {
        "Change thumbnail"
    };
    let description = s
        .project
        .as_ref()
        .map(|project| project.title.name().to_owned());
    let provider_label = if artwork.tmdb { "TMDb" } else { "OMDb" };
    let mut popup_layer = Vec::new();
    let accent = kit().c.bg_accent;

    let provider = Select::new("artwork-provider", &["TMDb", "OMDb"])
        .label("Artwork provider")
        .current(Some(provider_label))
        .appearance(SelectAppearance::Field)
        .width(180.0)
        .disabled(blocked)
        .open_state(&s.actions.artwork_picker, |s: &mut State| {
            &mut s.actions.artwork_picker
        })
        .on_choose(|s: &mut State, value: &str, _: &mut Tx| {
            let tmdb = value == "TMDb";
            if s.actions
                .artwork
                .as_ref()
                .is_some_and(|artwork| artwork.tmdb != tmdb)
            {
                s.load_artwork_provider(tmdb);
            }
        })
        .build(kit(), &mut popup_layer);

    let mut controls = row()
        .key("artwork-controls")
        .w_full()
        .gap(10.0)
        .items_center()
        .child(muted("Provider"))
        .child(provider);
    if artwork.tmdb {
        controls = controls.child(el().grow(1.0));
    } else {
        controls = controls
            .child(
                search_field(
                    "omdb-query",
                    "Title or IMDb ID",
                    &artwork.query,
                    blocked,
                    |s: &mut State| &mut s.actions.artwork.as_mut().expect("artwork dialog").query,
                )
                .grow(1.0)
                .min_w(0.0),
            )
            .child(
                Button::new("Search")
                    .variant(ButtonVariant::Neutral)
                    .disabled(blocked)
                    .on_press(|s: &mut State| s.load_artwork_provider(false))
                    .build(kit())
                    .key("omdb-search"),
            );
    }

    let mut candidates = col()
        .key("artwork-candidates")
        .w_full()
        .min_w(0.0)
        .h(if compact { 300.0 } else { 448.0 })
        .min_h(0.0)
        .gap(8.0)
        .scroll(ScrollSpec::default());
    if !compact {
        candidates = candidates.grow(1.0);
    }
    if artwork.tmdb {
        if let Some(status) = crate::view::load_status(&artwork.gallery, "TMDb gallery") {
            candidates = candidates.child(status.key("artwork-load-status"));
        }
        if let Some(images) = &artwork.gallery.value {
            if images.is_empty() {
                candidates = candidates.child(muted("No images available.").key("artwork-empty"));
            }
            let ratio = if artwork.art == "poster" {
                2.0 / 3.0
            } else {
                16.0 / 9.0
            };
            let (cell_w, cell_h) = if artwork.art == "poster" {
                (140.0, 268.0)
            } else if compact {
                let width = (window_width - 56.0).max(120.0);
                (width, (width - 12.0) * 9.0 / 16.0 + 60.0)
            } else {
                (260.0, 208.0)
            };
            // Build only the visible thumbnails. A title can have hundreds of
            // TMDb images; mounting them all makes touch scrolling stall on iOS.
            candidates =
                candidates.child(col().key("artwork-gallery").w_full().gap(8.0).virtual_grid(
                    images.len(),
                    (cell_w, cell_h),
                    |s: &State, i| {
                        let path = s
                            .actions
                            .artwork
                            .as_ref()
                            .and_then(|art| art.gallery.value.as_ref())
                            .and_then(|images| images.get(i))
                            .map_or("", |image| image.path.as_str());
                        if path.is_empty() {
                            format!("gallery-{i}").into()
                        } else {
                            format!("tmdb-{path}").into()
                        }
                    },
                    move |s: &State, i| {
                        let Some(artwork) = &s.actions.artwork else {
                            return el();
                        };
                        let Some(candidate) = artwork
                            .gallery
                            .value
                            .as_ref()
                            .and_then(|images| images.get(i))
                        else {
                            return el();
                        };
                        let blocked = s.actions.busy || artwork.status.pending;
                        artwork_gallery_tile(
                            artwork, candidate, blocked, cell_w, cell_h, ratio, accent,
                        )
                    },
                ));
        }
    } else {
        if artwork.art == "thumb" {
            candidates = candidates.child(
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
                let url = omdb_poster_url(&entry.poster);
                let available = url.is_some();
                let selected = artwork.selected.as_ref() == Some(&id);
                let is_current = entry.imdb == artwork.imdb;
                let meta = col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(body(format!("{} ({})", entry.title, entry.year)))
                    .child(muted(if is_current {
                        "This title".into()
                    } else {
                        entry.imdb.clone()
                    }));
                let mut contents = row().gap(8.0).items_center().child(meta);
                if selected {
                    contents = contents.child(
                        Badge::new("Selected")
                            .icon(&icons::CHECK)
                            .fill(accent)
                            .color(Color::WHITE)
                            .border_color(Color::TRANSPARENT)
                            .build(kit()),
                    );
                } else if is_current {
                    contents = contents.child(Badge::new("Current").build(kit()));
                }
                if !available {
                    contents = contents.child(muted("No poster"));
                }
                crate::view::interactive(
                    row()
                        .key(format!("omdb-{id}"))
                        .role("button")
                        .label(format!("OMDb {} ({})", entry.title, entry.year))
                        .focusable(true)
                        .w_full()
                        .padding(10.0)
                        .radius(8.0)
                        .border(2.0, if selected { accent } else { Color::TRANSPARENT })
                        .fill(if selected {
                            accent.alpha(0.12)
                        } else {
                            theme().control_track
                        })
                        .child(contents),
                )
                .on_press(move |s: &mut State| s.artwork_preview(id.clone(), url.clone()))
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
    let dims = if compact && artwork.art == "poster" {
        (120.0, 180.0)
    } else if compact {
        (192.0, 108.0)
    } else if artwork.art == "poster" {
        (250.0, 375.0)
    } else {
        (320.0, 180.0)
    };
    let caption = match &artwork.selected {
        Some(key) if !artwork.images.contains_key(key) => "Loading preview…",
        Some(_) if preview.is_none() => "Preview unavailable",
        Some(_) => "Selected preview",
        None if preview.is_some() => "Current artwork",
        None => "Select an image to preview",
    };
    let detail = match &artwork.selected {
        Some(selected) if artwork.tmdb => artwork
            .gallery
            .value
            .as_ref()
            .and_then(|images| images.iter().find(|image| &image.path == selected))
            .map(|image| format!("{} × {} · TMDb", image.width, image.height)),
        Some(_) => Some("OMDb".into()),
        None => Some(format!(
            "{} · {}",
            if artwork.art == "poster" {
                "Poster"
            } else {
                "Thumbnail"
            },
            provider_label
        )),
    };
    let preview_col = col()
        .key("artwork-preview")
        .w(dims.0 + 12.0)
        .shrink_by(0.0)
        .gap(8.0)
        .child(
            el().padding(6.0)
                .radius(10.0)
                .fill(theme().control_track)
                .border(1.0, kit().c.border_base)
                .child(image(preview, dims, caption)),
        )
        .child(muted(caption))
        .children(detail.map(muted));

    let browser = if compact {
        col()
            .key("artwork-browser")
            .w_full()
            .min_h(0.0)
            .items_start()
            .child(candidates)
    } else {
        row()
            .key("artwork-browser")
            .w_full()
            .min_h(0.0)
            .gap(20.0)
            .items_start()
            .child(candidates)
            .child(preview_col)
    };
    let body = col()
        .key("artwork-body")
        .w_full()
        .min_h(0.0)
        .gap(12.0)
        .child(controls)
        .child(browser);

    let primary_kind = artwork_primary_kind(s, artwork);
    let primary_label = if s.actions.busy {
        "Uploading…"
    } else if artwork.status.pending {
        "Checking Jellyfin…"
    } else {
        match primary_kind {
            ArtworkPrimary::Replace => "Replace on Jellyfin",
            ArtworkPrimary::Upload if artwork.status.error.is_some() => "Retry upload",
            ArtworkPrimary::SaveAndUpload | ArtworkPrimary::Upload => "Upload to Jellyfin",
            ArtworkPrimary::None => {
                if artwork_ready_status(artwork).is_some_and(|status| status.uploaded) {
                    "Already on Jellyfin"
                } else {
                    "Upload to Jellyfin"
                }
            }
        }
    };
    let primary_key = if primary_kind == ArtworkPrimary::Replace {
        "art-replace"
    } else {
        "art-upload"
    };
    let busy = s.actions.busy;
    let primary_disabled = primary_kind == ArtworkPrimary::None || busy;
    let footer = if compact {
        col().items_center()
    } else {
        row().justify_end()
    }
    .key("artwork-actions")
    .w_full()
    .gap(8.0)
    .items_center()
    .child(
        Button::new("Save locally")
            .variant(ButtonVariant::Outline)
            .disabled(blocked || !artwork_selected_valid(artwork))
            .on_press(State::save_artwork)
            .build(kit())
            .key("art-apply"),
    )
    .child(
        Button::new(primary_label)
            .variant(if s.actions.busy {
                ButtonVariant::Loading
            } else {
                ButtonVariant::Submit
            })
            .disabled(primary_disabled)
            .on_press(State::artwork_primary_action)
            .build(kit())
            .key(primary_key),
    );

    let mut dialog = Dialog::new("artwork-dialog", title)
        .open(true)
        .width(960.0)
        .body_padded(true)
        .body_scrollable(true)
        .close_disabled(s.actions.busy)
        .on_close(State::close_action_dialogs)
        .on_key(artwork_dialog_key)
        .footer(footer);
    if compact {
        dialog = dialog.fit().layer_margin(12.0);
    } else {
        dialog = dialog.height(700.0);
    }
    if let Some(description) = description {
        dialog = dialog.description(description);
    }
    dialog.child(body).build(kit(), layer);
    layer.extend(popup_layer);
}

fn replace_artwork_dialog(artwork: &Artwork, layer: &mut Vec<El>) {
    let Some(status) = artwork_upload_status(artwork) else {
        return;
    };
    let art = if artwork.art == "poster" {
        "poster"
    } else {
        "thumbnail"
    };
    let destination = if status.destination.is_empty() {
        "the existing artwork".to_owned()
    } else {
        status.destination.clone()
    };
    Dialog::alert("replace-artwork-dialog", "Replace artwork on Jellyfin?")
        .open(true)
        .width(540.0)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .close_button(false)
        .focus_return("art-replace")
        .on_close(State::dismiss_artwork_replace)
        .child(
            col()
                .key("artwork-replace-body")
                .gap(14.0)
                .child(
                    text(format!(
                        "Jellyfin already has a {art} for this title. Continuing will replace:"
                    ))
                    .font(rune::tok::type_::BODY)
                    .color(theme().text)
                    .wrap(),
                )
                .child(
                    text(destination)
                        .key("artwork-replace-destination")
                        .font(rune::tok::type_::BODY)
                        .color(theme().text_secondary)
                        .wrap(),
                ),
        )
        .footer(
            row()
                .key("artwork-replace-actions")
                .gap(8.0)
                .items_center()
                .child(
                    Button::new("Cancel")
                        .variant(ButtonVariant::Neutral)
                        .on_press(State::dismiss_artwork_replace)
                        .build(kit())
                        .key("artwork-replace-cancel"),
                )
                .child(
                    Button::new("Replace artwork")
                        .variant(ButtonVariant::Danger)
                        .on_press(State::confirm_replace_artwork)
                        .build(kit())
                        .key("artwork-replace-confirm"),
                ),
        )
        .build(kit(), layer);
}

fn cleanup_dialog(s: &State, cleanup: &Cleanup, layer: &mut Vec<El>) {
    let busy = s.actions.busy;
    let title = if cleanup.targets.len() == 1 {
        "Remove empty local folder?"
    } else {
        "Remove empty local folders?"
    };
    let ignored_count: usize = cleanup
        .targets
        .iter()
        .map(|target| target.ignored_files.len())
        .sum();
    let mut targets = col()
        .key("cleanup-targets")
        .w_full()
        .gap(10.0)
        .padding(12.0)
        .radius(8.0)
        .fill(theme().control_track)
        .border(1.0, kit().c.border_muted);
    for target in &cleanup.targets {
        let folder = match target.tree {
            Tree::Raw => "Raw folder",
            Tree::Compressed => "Compressed folder",
        };
        targets = targets.child(
            row()
                .key(format!("cleanup-target-{}", target.tree.wire()))
                .w_full()
                .min_w(0.0)
                .gap(9.0)
                .items_center()
                .child(glyph(&icons::FOLDER, 18.0, theme().text_secondary))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(3.0)
                        .child(body(folder))
                        .child(
                            text(&target.path)
                                .font(rune::tok::type_::LABEL)
                                .color(theme().text_secondary)
                                .wrap(),
                        ),
                ),
        );
    }
    let mut body = col()
        .key("cleanup-body")
        .gap(14.0)
        .child(
            text("These folders contain no media or other files. Only ignored system files will be discarded.")
                .font(rune::tok::type_::BODY)
                .color(theme().text_secondary)
                .wrap(),
        )
        .child(targets);
    if ignored_count > 0 {
        body = body.child(
            text(if ignored_count == 1 {
                "1 ignored file will also be removed.".to_owned()
            } else {
                format!("{ignored_count} ignored files will also be removed.")
            })
            .key("cleanup-ignored-summary")
            .font(rune::tok::type_::BODY)
            .color(theme().text_secondary)
            .wrap(),
        );
        let toggle_label = match (cleanup.ignored_open, ignored_count) {
            (false, 1) => "Show 1 ignored file".to_owned(),
            (true, 1) => "Hide 1 ignored file".to_owned(),
            (false, count) => format!("Show {count} ignored files"),
            (true, count) => format!("Hide {count} ignored files"),
        };
        body = body.child(
            Button::new(toggle_label)
                .variant(ButtonVariant::Ghost)
                .icon(if cleanup.ignored_open {
                    &icons::CHEVRON_DOWN
                } else {
                    &icons::CHEVRON_RIGHT
                })
                .on_press(State::toggle_cleanup_details)
                .disabled(busy)
                .build(kit())
                .key("cleanup-ignored-toggle")
                .w_fit(),
        );
        if cleanup.ignored_open {
            let mut list = col()
                .key("cleanup-ignored-list")
                .gap(4.0)
                .padding(10.0)
                .radius(6.0)
                .fill(theme().control_track);
            for target in &cleanup.targets {
                let folder = match target.tree {
                    Tree::Raw => "Raw",
                    Tree::Compressed => "Compressed",
                };
                for file in &target.ignored_files {
                    list = list.child(
                        text(format!("{folder} · {file}"))
                            .font(rune::tok::type_::LABEL)
                            .color(theme().text_secondary)
                            .wrap(),
                    );
                }
            }
            body = body.child(list);
        }
    }
    body = body.child(
        text("These folders will be removed permanently. This cannot be undone.")
            .key("cleanup-permanent-note")
            .font(rune::tok::type_::BODY)
            .color(theme().text_secondary)
            .wrap(),
    );
    if let Some(error) = &cleanup.error {
        body = body.child(
            Callout::danger()
                .title("Could not remove empty folders")
                .description(error.clone())
                .role("alert")
                .build(kit())
                .key("cleanup-error"),
        );
    }
    let mut footer = row().gap(8.0).items_center().child(
        Button::new("Cancel")
            .variant(ButtonVariant::Neutral)
            .disabled(busy)
            .on_press(State::cancel_cleanup)
            .build(kit())
            .key("cleanup-cancel"),
    );
    if cleanup.error.is_some() {
        footer = footer.child(
            Button::new("Refresh files")
                .variant(ButtonVariant::Outline)
                .icon(&icons::REFRESH)
                .disabled(busy)
                .on_press(State::refresh_after_cleanup_error)
                .build(kit())
                .key("cleanup-refresh"),
        );
    } else {
        let confirm_label = if busy {
            "Removing…"
        } else if cleanup.targets.len() == 1 {
            "Remove folder"
        } else {
            "Remove folders"
        };
        footer = footer.child(
            Button::new(confirm_label)
                .variant(if busy {
                    ButtonVariant::Loading
                } else {
                    ButtonVariant::Danger
                })
                .icon(&icons::TRASH)
                .disabled(busy)
                .on_press(State::confirm_cleanup)
                .build(kit())
                .key("cleanup-confirm"),
        );
    }
    Dialog::alert("cleanup-folders-dialog", title)
        .open(true)
        .width(540.0)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .close_button(false)
        .close_disabled(busy)
        .focus_return(cleanup.focus_return.clone())
        .on_close(State::cancel_cleanup)
        .child(body)
        .footer(footer)
        .build(kit(), layer);
}

fn delete_dialog(s: &State, delete: &Delete, layer: &mut Vec<El>) {
    let busy = s.actions.busy;
    let local = delete.side == Side::Local;
    let title = if local {
        "Delete local file?"
    } else {
        "Delete file from Jellyfin?"
    };
    let location = if local { "Local drive" } else { "Jellyfin" };
    let other = if local { "Jellyfin" } else { "local drive" };
    let backup_callout: Option<(Callout, String, String)> = match delete.backup {
        DeleteBackup::Verified => None,
        DeleteBackup::Unverified => Some((
            Callout::warning(),
            "Other copy is not verified".into(),
            format!("A copy exists on {other}, but it has not been verified as identical."),
        )),
        DeleteBackup::Missing => Some((
            Callout::warning(),
            "No other copy found".into(),
            format!("No copy was found on {other}. This may be the only copy."),
        )),
        DeleteBackup::Unavailable => Some((
            Callout::warning(),
            "Other location unavailable".into(),
            format!("{other} could not be checked, so another copy could not be verified."),
        )),
    };
    let mut body = col().key("delete-body").gap(14.0).child(
        row()
            .key("delete-file-summary")
            .gap(10.0)
            .items_center()
            .child(glyph(
                if local { &icons::LOCAL } else { &icons::REMOTE },
                18.0,
                theme().text_secondary,
            ))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(3.0)
                    .child(
                        text(&delete.label)
                            .font(rune::tok::type_::TITLE)
                            .color(theme().text)
                            .wrap(),
                    )
                    .child(muted(format!("{location} · {}", size(delete.copy.bytes))))
                    .child(
                        text(&delete.copy.path)
                            .key("delete-path")
                            .font(rune::tok::type_::LABEL)
                            .color(theme().text_secondary)
                            .wrap(),
                    ),
            ),
    );
    if let Some((callout, title, description)) = backup_callout {
        body = body.child(
            callout
                .title(title)
                .description(description)
                .build(kit())
                .key("delete-backup"),
        );
    }
    body = body.child(
        text(if local {
            "This permanently deletes the local file. It cannot be undone."
        } else {
            "This permanently deletes the file from Jellyfin. It cannot be undone."
        })
        .key("delete-permanent-note")
        .font(rune::tok::type_::BODY)
        .color(theme().text_secondary)
        .wrap(),
    );
    if !delete.backup.verified() {
        body = body.child(
            Checkbox::new(delete.acknowledged)
                .label("I understand this file cannot be restored")
                .on_toggle(State::toggle_delete_ack)
                .disabled(busy)
                .wrap()
                .build(kit())
                .key("delete-ack"),
        );
    }
    if let Some(error) = &delete.error {
        body = body.child(
            Callout::danger()
                .title("Could not delete this file")
                .description(error.clone())
                .role("alert")
                .build(kit())
                .key("delete-error"),
        );
    }
    let mut footer = row().key("delete-actions").gap(8.0).items_center().child(
        Button::new("Cancel")
            .variant(ButtonVariant::Neutral)
            .disabled(busy)
            .on_press(State::cancel_delete)
            .build(kit())
            .key("delete-cancel"),
    );
    if delete.error.is_some() {
        footer = footer.child(
            Button::new("Refresh files")
                .variant(ButtonVariant::Outline)
                .icon(&icons::REFRESH)
                .disabled(busy)
                .on_press(State::refresh_after_delete_error)
                .build(kit())
                .key("delete-refresh"),
        );
    } else {
        let confirm_label = if busy {
            "Deleting…"
        } else if local {
            "Delete local file"
        } else {
            "Delete from Jellyfin"
        };
        footer = footer.child(
            Button::new(confirm_label)
                .variant(if busy {
                    ButtonVariant::Loading
                } else {
                    ButtonVariant::Danger
                })
                .icon(&icons::TRASH)
                .disabled(
                    busy || !s.comparison_current(&[Side::Local, Side::Remote])
                        || (!delete.backup.verified() && !delete.acknowledged),
                )
                .on_press(State::confirm_delete)
                .build(kit())
                .key("delete-confirm"),
        );
    }
    Dialog::alert("delete-file-dialog", title)
        .open(true)
        .width(540.0)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .close_button(false)
        .close_disabled(busy)
        .focus_return(delete.focus_return.clone())
        .on_close(State::cancel_delete)
        .child(body)
        .footer(footer)
        .build(kit(), layer);
}

pub fn notifications(s: &State, bottom_inset: f32) -> Option<El> {
    if s.actions.notices.is_empty() {
        return None;
    }
    let k = kit();
    let mut region = ToastRegion::new().pin(None, None, Some(20.0), Some(bottom_inset));
    for notice in s.actions.notices.iter().rev().take(3) {
        let id = notice.id;
        let (icon, ink) = if notice.error {
            (&icons::CLOSE, k.c.danger.fg)
        } else if notice.job.is_some() {
            (&icons::ACTIVITY, k.c.success.fg)
        } else {
            (&icons::QUEUE, k.c.info.fg)
        };
        let mut toast = Toast::new(format!("notice-{id}"), &notice.message)
            .width(360.0)
            .wrap_title(true)
            .lead(glyph(icon, 16.0, ink))
            .on_close(move |s: &mut State| s.actions.notices.retain(|notice| notice.id != id));
        if let Some(job) = notice.job {
            toast = toast.action(k, "View job", false, move |s: &mut State, _| {
                s.actions.notices.retain(|notice| notice.id != id);
                s.show_history_job(job);
            });
        }
        region = region.toast(toast.build(k));
    }
    Some(region.build(k))
}

#[cfg(test)]
mod tests {
    use super::*;
    use media_client::FolderCleanup;
    use rune::{Env, Runtime};

    #[test]
    fn job_toast_opens_history_and_dismisses_itself() {
        let mut state = State::new();
        state.fixture(false);
        state.notify("Completed encode · Example Movie".into(), false, Some(217));
        let mut app = Runtime::new(state, crate::view::app, (960.0, 700.0), Env::new(true, 1.0));
        app.frame(0.0);
        app.settle_all();
        app.frame(0.0);
        let action = app
            .elements()
            .into_iter()
            .find(|node| {
                node.path.contains("notice-1") && node.label.as_deref() == Some("View job")
            })
            .expect("native toast action");
        let [x, y, w, h] = action.rect;
        app.pointer_down(x + w / 2.0, y + h / 2.0);
        app.pointer_up(x + w / 2.0, y + h / 2.0);
        app.frame(1.0 / 60.0);
        assert!(app.state.queue_open && app.state.history_open);
        assert_eq!(app.state.actions.history_target, Some(217));
        assert!(app.state.actions.notices.is_empty());
    }

    fn artwork_app(size: (f32, f32)) -> Runtime<State> {
        let mut state = State::new();
        state.fixture_project();
        state.project.as_mut().unwrap().title.folder = "Example [imdbid-tt1234567]".into();
        state.open_artwork("poster");
        let mut app = Runtime::new(state, crate::view::app, size, Env::new(true, 1.0));
        app.frame(0.0);
        let gallery = &mut app.state.actions.artwork.as_mut().unwrap().gallery;
        gallery.finish(Ok((0..9)
            .map(|index| GalleryImage {
                path: format!("/art-{index}.jpg"),
                width: 600,
                height: 900,
            })
            .collect()));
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
                replace: false,
            }));
        app.invalidate();
        app.frame(1.0 / 60.0);
        app.settle_all();
        app.frame(0.0);
        app
    }

    fn click_rect(app: &mut Runtime<State>, rect: [f32; 4]) {
        let (x, y) = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
        app.pointer_down(x, y);
        app.pointer_up(x, y);
        app.frame(1.0 / 60.0);
    }

    #[test]
    fn artwork_dialog_has_roomy_layout_dropdown_and_keyboard_navigation() {
        let mut app = artwork_app((960.0, 700.0));
        for old in [
            "art-poster",
            "art-thumb",
            "art-TMDb",
            "art-OMDb",
            "art-review-upload",
            "art-close",
        ] {
            assert!(app.find(old).is_none(), "{old} should be removed");
        }
        assert!(app.find("art-apply").is_some());
        assert!(app.find("art-upload").is_some());
        let dialog = app
            .elements()
            .into_iter()
            .find(|node| node.key.as_deref() == Some("artwork-dialog-dialog"))
            .unwrap()
            .rect;
        assert!(dialog[2] >= 900.0 && dialog[3] >= 650.0, "{dialog:?}");
        let body = app
            .elements()
            .into_iter()
            .find(|node| node.key.as_deref() == Some("artwork-body"))
            .unwrap()
            .rect;
        assert!(body[0] >= dialog[0] + 12.0, "{body:?} in {dialog:?}");
        assert!(body[0] + body[2] <= dialog[0] + dialog[2] - 12.0);
        let candidates = app
            .elements()
            .into_iter()
            .find(|node| node.key.as_deref() == Some("artwork-candidates"))
            .unwrap()
            .rect;
        let browser = app
            .elements()
            .into_iter()
            .find(|node| node.key.as_deref() == Some("artwork-browser"))
            .unwrap()
            .rect;
        assert!(
            candidates[3] <= browser[3] + 0.5,
            "{candidates:?} {browser:?}"
        );
        let preview = app
            .elements()
            .into_iter()
            .find(|node| node.key.as_deref() == Some("artwork-preview"))
            .unwrap()
            .rect;
        assert!(preview[1] + preview[3] <= browser[1] + browser[3] + 0.5);

        for key in [Key::Right, Key::Right, Key::Down, Key::Left, Key::Up] {
            app.key(KeyEvent {
                key,
                mods: Mods::default(),
            });
            app.frame(1.0 / 60.0);
        }
        assert_eq!(
            app.state
                .actions
                .artwork
                .as_ref()
                .unwrap()
                .selected
                .as_deref(),
            Some("/art-0.jpg")
        );
        app.key(KeyEvent {
            key: Key::Right,
            mods: Mods::default(),
        });
        app.frame(1.0 / 60.0);
        assert_eq!(
            app.state
                .actions
                .artwork
                .as_ref()
                .unwrap()
                .selected
                .as_deref(),
            Some("/art-1.jpg")
        );
        assert!(app.elements().iter().any(|node| {
            node.label.as_deref() == Some("Selected") || node.text.as_deref() == Some("Selected")
        }));

        let trigger = app.find("artwork-provider-trigger").unwrap();
        click_rect(&mut app, [trigger.0, trigger.1, 0.0, 0.0]);
        assert!(app.find("artwork-provider-content").is_some());
        let omdb = app
            .elements()
            .into_iter()
            .find(|node| {
                node.key.as_deref() == Some("option1") && node.path.contains("artwork-provider")
            })
            .unwrap()
            .rect;
        click_rect(&mut app, omdb);
        app.frame(1.0 / 60.0);
        assert!(!app.state.actions.artwork.as_ref().unwrap().tmdb);
        assert!(app.find("artwork-provider-content").is_none());
        assert!(app.find("omdb-query").is_some());

        app.key(KeyEvent {
            key: Key::Command('f'),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        app.frame(1.0 / 60.0);
        assert!(
            app.elements()
                .iter()
                .any(|node| node.focused && node.path.contains("omdb-query"))
        );

        let trigger = app.find("artwork-provider-trigger").unwrap();
        click_rect(&mut app, [trigger.0, trigger.1, 0.0, 0.0]);
        let tmdb = app
            .elements()
            .into_iter()
            .find(|node| {
                node.key.as_deref() == Some("option0") && node.path.contains("artwork-provider")
            })
            .unwrap()
            .rect;
        click_rect(&mut app, tmdb);
        assert!(app.state.actions.artwork.as_ref().unwrap().tmdb);
        assert!(app.find("omdb-query").is_none());
    }

    #[test]
    fn compact_artwork_gallery_is_visible_virtualized_and_inside_safe_area() {
        let mut state = State::new();
        state.fixture_project();
        state.project.as_mut().unwrap().title.folder = "Example [imdbid-tt1234567]".into();
        state.open_artwork("poster");
        let mut app = Runtime::new(state, crate::view::app, (390.0, 844.0), Env::new(true, 1.0));
        app.set_safe_area([47.0, 0.0, 34.0, 0.0]);
        app.frame(0.0);
        let gallery = &mut app.state.actions.artwork.as_mut().unwrap().gallery;
        gallery.finish(Ok((0..200)
            .map(|index| GalleryImage {
                path: format!("/art-{index}.jpg"),
                width: 600,
                height: 900,
            })
            .collect()));
        app.invalidate();
        app.frame(1.0 / 60.0);
        app.settle_all();
        app.frame(0.0);

        fn element(app: &Runtime<State>, key: &str) -> rune::ElementInfo {
            app.elements()
                .into_iter()
                .find(|node| node.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} is not mounted"))
        }
        let candidates = element(&app, "artwork-candidates").rect;
        assert!(candidates[2] > 300.0, "{candidates:?}");
        assert!(candidates[3] >= 290.0, "{candidates:?}");
        assert!(app.find("artwork-preview").is_none());

        let mounted = app
            .elements()
            .into_iter()
            .filter(|node| {
                node.label
                    .as_deref()
                    .is_some_and(|label| label.starts_with("TMDb artwork"))
            })
            .count();
        assert!(
            mounted > 0 && mounted < 30,
            "mounted {mounted} of 200 tiles"
        );
        let first = element(&app, "tmdb-/art-0.jpg").rect;
        assert!(
            first[2] >= 100.0 && first[0] >= candidates[0],
            "{first:?} {candidates:?}"
        );
        click_rect(&mut app, first);
        app.frame(0.0);
        assert_eq!(
            app.state
                .actions
                .artwork
                .as_ref()
                .unwrap()
                .selected
                .as_deref(),
            Some("/art-0.jpg")
        );

        let scrim = element(&app, "artwork-dialog-scrim").rect;
        assert!((scrim[1] - 47.0).abs() < 0.5, "{scrim:?}");
        assert!((scrim[3] - (844.0 - 47.0 - 34.0)).abs() < 0.5, "{scrim:?}");
        let dialog = element(&app, "artwork-dialog-dialog").rect;
        assert!(
            dialog[1] >= 47.0 && dialog[1] + dialog[3] <= 810.0,
            "{dialog:?}"
        );
    }

    #[test]
    fn compact_thumbnail_gallery_uses_wide_cards() {
        let mut state = State::new();
        state.fixture_project();
        state.project.as_mut().unwrap().title.folder = "Example [imdbid-tt1234567]".into();
        state.open_artwork("thumb");
        state
            .actions
            .artwork
            .as_mut()
            .unwrap()
            .gallery
            .finish(Ok(vec![GalleryImage {
                path: "/wide.jpg".into(),
                width: 1920,
                height: 1080,
            }]));
        let mut app = Runtime::new(state, crate::view::app, (390.0, 844.0), Env::new(true, 1.0));
        app.frame(0.0);
        app.settle_all();
        app.frame(0.0);
        let tile = app
            .elements()
            .into_iter()
            .find(|node| node.key.as_deref() == Some("tmdb-/wide.jpg"))
            .unwrap();
        assert!(tile.rect[2] >= 320.0, "{:?}", tile.rect);
        assert!(app.find("artwork-preview").is_none());
        assert!(app.find("artwork-footer-info").is_none());
    }

    #[test]
    fn artwork_status_waits_for_existing_current_artwork() {
        use std::time::Duration;
        use tokio::io::{AsyncBufReadExt, BufReader};
        use tokio::net::TcpListener;

        let runtime = tokio::runtime::Runtime::new().unwrap();
        let listener = runtime.block_on(async { TcpListener::bind("127.0.0.1:0").await.unwrap() });
        let addr = listener.local_addr().unwrap();
        let mut state = State::new();
        state.fixture_project();
        state.project.as_mut().unwrap().title.folder = "Example [imdbid-tt1234567]".into();
        // Open before attaching a runtime: provider requests are not spawned yet.
        state.open_artwork("poster");
        state.client = Some(Client::new(&format!("http://{addr}")).unwrap());
        state.runtime = Some(runtime);
        state.waker = Some(Arc::new(|| {}));
        let generation = state.actions.generation;

        state.apply_action_update(ActionUpdate::Gallery(
            generation,
            Ok(vec![]),
            Ok(ArtworkSelection {
                poster: String::new(),
                thumb: String::new(),
                has_poster: false,
                has_thumb: false,
            }),
        ));
        assert!(!state.actions.artwork.as_ref().unwrap().current_available);
        assert!(
            state
                .actions
                .artwork
                .as_ref()
                .unwrap()
                .status
                .value
                .is_none()
        );
        assert!(
            state
                .actions
                .artwork
                .as_ref()
                .unwrap()
                .status
                .error
                .is_none()
        );
        state.runtime.as_ref().unwrap().block_on(async {
            assert!(
                tokio::time::timeout(Duration::from_millis(150), listener.accept())
                    .await
                    .is_err(),
                "no poster-status request should run without current artwork"
            );
        });

        state.apply_action_update(ActionUpdate::Gallery(
            generation,
            Ok(vec![]),
            Ok(ArtworkSelection {
                poster: "/poster.jpg".into(),
                thumb: String::new(),
                has_poster: true,
                has_thumb: false,
            }),
        ));
        assert!(state.actions.artwork.as_ref().unwrap().current_available);
        assert!(state.actions.artwork.as_ref().unwrap().status.pending);
        state.runtime.as_ref().unwrap().block_on(async {
            let (stream, _) = tokio::time::timeout(Duration::from_secs(3), listener.accept())
                .await
                .unwrap()
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            assert!(
                line.starts_with("GET /api/v1/library/poster-status?")
                    && line.contains("art=poster"),
                "{line:?}"
            );
        });
    }

    #[test]
    fn artwork_upload_saves_checks_and_queues_in_one_action() {
        use std::time::Duration;
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        use tokio::net::TcpListener;

        let mut state = State::new();
        state.fixture_project();
        state.offline = false;
        state.project.as_mut().unwrap().title.folder = "Example [imdbid-tt1234567]".into();
        state.open_artwork("poster");
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let listener = runtime.block_on(async { TcpListener::bind("127.0.0.1:0").await.unwrap() });
        let addr = listener.local_addr().unwrap();
        state.client = Some(Client::new(&format!("http://{addr}")).unwrap());
        state.runtime = Some(runtime);
        state.waker = Some(std::sync::Arc::new(|| {}));
        {
            let artwork = state.actions.artwork.as_mut().unwrap();
            artwork.selected = Some("/art-0.jpg".into());
            artwork.status = Load::default();
        }
        state.save_and_upload_artwork();
        assert!(state.actions.busy);

        let requests = [
            ("POST /api/v1/tmdb/gallery", "204 No Content", ""),
            (
                "GET /api/v1/library/poster-status",
                "200 OK",
                r#"{"Uploaded":false,"Destination":"poster.jpg","Fingerprint":"demo","Replace":false}"#,
            ),
            (
                "POST /api/v1/library/poster-upload",
                "200 OK",
                r#"{"jobIds":[999]}"#,
            ),
        ];
        state.runtime.as_ref().unwrap().block_on(async move {
            tokio::time::timeout(Duration::from_secs(5), async move {
                for (index, (route, status, body)) in requests.into_iter().enumerate() {
                    let (stream, _) = listener.accept().await.unwrap();
                    let mut reader = BufReader::new(stream);
                    let mut request_line = String::new();
                    reader.read_line(&mut request_line).await.unwrap();
                    assert!(
                        request_line.starts_with(route),
                        "{request_line:?} should start with {route}"
                    );
                    let mut length = 0usize;
                    loop {
                        let mut line = String::new();
                        reader.read_line(&mut line).await.unwrap();
                        if line == "\r\n" {
                            break;
                        }
                        if let Some(value) =
                            line.to_ascii_lowercase().strip_prefix("content-length:")
                        {
                            length = value.trim().parse().unwrap();
                        }
                    }
                    let mut request_body = vec![0; length];
                    if length > 0 {
                        reader.read_exact(&mut request_body).await.unwrap();
                    }
                    if index == 0 {
                        assert!(String::from_utf8_lossy(&request_body).contains("/art-0.jpg"));
                    }
                    if index == 2 {
                        let request_body = String::from_utf8(request_body).unwrap();
                        assert!(request_body.contains(r#""fingerprint":"demo""#));
                        assert!(request_body.contains(r#""replace":false"#));
                    }
                    let response = if body.is_empty() {
                        format!(
                            "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                    } else {
                        format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    };
                    reader
                        .get_mut()
                        .write_all(response.as_bytes())
                        .await
                        .unwrap();
                }
            })
            .await
            .unwrap();
            tokio::time::sleep(Duration::from_millis(30)).await;
        });
        state.client = None;
        let mut tx = Tx::default();
        for _ in 0..50 {
            state.poll(0.0, &mut tx);
            if !state.actions.busy {
                break;
            }
            state.runtime.as_ref().unwrap().block_on(async {
                tokio::time::sleep(Duration::from_millis(10)).await;
            });
        }
        assert!(!state.actions.busy);
        assert!(state.actions.artwork.is_none());
        assert!(state.actions.tracked_jobs.contains(&999));
        assert!(
            state
                .actions
                .notices
                .iter()
                .any(|notice| notice.message == "Artwork upload queued")
        );
    }

    #[test]
    fn artwork_replace_confirmation_queues_the_replacement() {
        use std::time::Duration;
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        use tokio::net::TcpListener;

        let mut state = State::new();
        state.fixture_project();
        state.offline = false;
        state.project.as_mut().unwrap().title.folder = "Example [imdbid-tt1234567]".into();
        state.open_artwork("poster");
        state.apply_action_update(ActionUpdate::Saved(Ok(Change::Artwork(
            ArtworkOutcome::ReplacePending(
                Some("/art-0.jpg".into()),
                ArtworkUpload {
                    uploaded: false,
                    destination: "poster.jpg".into(),
                    fingerprint: "demo".into(),
                    replace: true,
                },
            ),
        ))));
        assert!(state.actions.artwork.as_ref().unwrap().replace_prompt);
        assert!(!state.actions.artwork.as_ref().unwrap().replace);

        let runtime = tokio::runtime::Runtime::new().unwrap();
        let listener = runtime.block_on(async { TcpListener::bind("127.0.0.1:0").await.unwrap() });
        let addr = listener.local_addr().unwrap();
        state.client = Some(Client::new(&format!("http://{addr}")).unwrap());
        state.runtime = Some(runtime);
        state.waker = Some(std::sync::Arc::new(|| {}));
        state.confirm_replace_artwork();
        assert!(!state.actions.artwork.as_ref().unwrap().replace_prompt);
        assert!(state.actions.artwork.as_ref().unwrap().replace);
        assert!(state.actions.busy);

        state.runtime.as_ref().unwrap().block_on(async move {
            tokio::time::timeout(Duration::from_secs(5), async move {
                let (stream, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(stream);
                let mut request_line = String::new();
                reader.read_line(&mut request_line).await.unwrap();
                assert!(
                    request_line.starts_with("POST /api/v1/library/poster-upload"),
                    "{request_line:?}"
                );
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).await.unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut request_body = vec![0; length];
                reader.read_exact(&mut request_body).await.unwrap();
                let request_body = String::from_utf8(request_body).unwrap();
                assert!(request_body.contains(r#""replace":true"#), "{request_body}");
                assert!(request_body.contains(r#""fingerprint":"demo""#));
                let body = r#"{"jobIds":[1001]}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                reader
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            })
            .await
            .unwrap();
            tokio::time::sleep(Duration::from_millis(30)).await;
        });
        state.client = None;
        let mut tx = Tx::default();
        for _ in 0..50 {
            state.poll(0.0, &mut tx);
            if !state.actions.busy {
                break;
            }
            state.runtime.as_ref().unwrap().block_on(async {
                tokio::time::sleep(Duration::from_millis(10)).await;
            });
        }
        assert!(!state.actions.busy);
        assert!(state.actions.artwork.is_none());
        assert!(state.actions.tracked_jobs.contains(&1001));
    }

    #[test]
    fn artwork_replace_pause_keeps_dialog_open_for_confirmation() {
        let mut app = artwork_app((960.0, 700.0));
        app.state.actions.artwork.as_mut().unwrap().selected = Some("/art-0.jpg".into());
        let status = ArtworkUpload {
            uploaded: false,
            destination: "poster.jpg".into(),
            fingerprint: "demo".into(),
            replace: true,
        };
        app.state
            .apply_action_update(ActionUpdate::Saved(Ok(Change::Artwork(
                ArtworkOutcome::ReplacePending(Some("/art-0.jpg".into()), status),
            ))));
        app.invalidate();
        app.frame(1.0 / 60.0);
        assert!(app.find("artwork-dialog-dialog").is_some());
        assert!(app.find("art-replace").is_some());
        assert!(app.find("art-upload").is_none());
        assert!(app.find("artwork-replace-confirm").is_some());
        assert!(app.find("artwork-replace-cancel").is_some());
        assert!(app.find("artwork-replace-destination").is_some());
        let artwork = app.state.actions.artwork.as_ref().unwrap();
        assert_eq!(artwork.selected.as_deref(), Some("/art-0.jpg"));
        assert_eq!(artwork.status.value.as_ref().unwrap().fingerprint, "demo");
        assert!(artwork.replace_prompt);

        let cancel = app
            .elements()
            .into_iter()
            .find(|node| node.key.as_deref() == Some("artwork-replace-cancel"))
            .unwrap()
            .rect;
        click_rect(&mut app, cancel);
        app.frame(1.0 / 60.0);
        assert!(app.find("artwork-replace-confirm").is_none());
        assert!(!app.state.actions.artwork.as_ref().unwrap().replace_prompt);
        assert!(app.find("art-replace").is_some());

        let replace = app
            .elements()
            .into_iter()
            .find(|node| node.key.as_deref() == Some("art-replace"))
            .unwrap()
            .rect;
        click_rect(&mut app, replace);
        app.frame(1.0 / 60.0);
        assert!(app.state.actions.artwork.as_ref().unwrap().replace_prompt);
        assert!(app.find("artwork-replace-confirm").is_some());
    }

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
        assert!(app.find("tmdb-/art-0.jpg").is_some());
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

    fn click_key(app: &mut Runtime<State>, key: &str) {
        let (x, y) = app
            .find(key)
            .unwrap_or_else(|| panic!("{key} is not visible"));
        app.pointer_down(x, y);
        app.pointer_up(x, y);
        app.frame(1.0 / 60.0);
    }

    fn delete_app() -> Runtime<State> {
        let mut state = State::new();
        state.fixture_project();
        state.offline = false;
        state.jobs.value.as_mut().unwrap().jobs.clear();
        state.detail.value.as_mut().unwrap().files[0].check = Some(media_client::CopyCheck {
            verified: true,
            checking: false,
        });
        let copy = state.detail.value.as_ref().unwrap().files[0]
            .local
            .clone()
            .unwrap();
        state.inspect("Main feature".into(), Side::Local, copy);
        let mut app = Runtime::new(
            state,
            crate::view::app,
            (1100.0, 760.0),
            Env::new(true, 1.0),
        );
        app.frame(0.0);
        app.settle_all();
        app.frame(0.0);
        app
    }

    #[test]
    fn copy_actions_menu_opens_shared_delete_confirmation_from_card_and_inspector() {
        let mut app = delete_app();
        let inspector_trigger =
            copy_actions_trigger_key("compressed/example", Side::Local, CopyMenuOrigin::Inspector);
        let elements = app.elements();
        let info = elements
            .iter()
            .find(|node| node.key.as_deref() == Some("file-info"))
            .unwrap()
            .rect;
        let title_row = elements
            .iter()
            .find(|node| node.key.as_deref() == Some("inspection-title-row"))
            .unwrap()
            .rect;
        let trigger = elements
            .iter()
            .find(|node| node.key.as_deref() == Some(inspector_trigger.as_str()))
            .unwrap()
            .rect;
        assert!(trigger[0] + trigger[2] >= info[0] + info[2] - 24.0);
        assert!(trigger[0] > title_row[0] + title_row[2] / 2.0);
        assert!(trigger[1] >= title_row[1] - 1.0);
        assert!(trigger[1] + trigger[3] <= title_row[1] + title_row[3] + 1.0);
        for (key, origin) in [
            ("info-local", CopyMenuOrigin::Card),
            ("file-info", CopyMenuOrigin::Inspector),
        ] {
            let (x, y) = app.find(key).unwrap();
            app.secondary_down(x, y);
            app.secondary_up(x, y);
            app.frame(1.0 / 60.0);
            let menu = app.state.actions.copy_menu.as_ref().unwrap();
            assert_eq!(menu.origin, origin);
            assert!(menu.point.is_some());
            app.key(KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            });
            app.frame(1.0 / 60.0);
            assert!(app.state.actions.copy_menu.is_none());
        }
        for origin in [CopyMenuOrigin::Card, CopyMenuOrigin::Inspector] {
            let trigger = copy_actions_trigger_key("compressed/example", Side::Local, origin);
            click_key(&mut app, &trigger);
            app.settle_all();
            app.frame(0.0);
            assert!(
                app.find(&format!("{trigger}-info")).is_some(),
                "missing file information item for {origin:?}"
            );
            assert!(app.find(&format!("{trigger}-delete")).is_some());
            click_key(&mut app, &format!("{trigger}-delete"));
            app.settle_all();
            app.frame(0.0);
            let delete = app.state.actions.delete.as_ref().unwrap();
            assert_eq!(delete.backup, DeleteBackup::Verified);
            assert!(delete.focus_return.starts_with(&trigger));
            assert!(app.find("delete-file-dialog-dialog").is_some());
            assert!(app.find("delete-ack").is_none());
            assert!(app.find("delete-backup").is_none());
            assert!(app.elements().iter().all(|node| {
                !node
                    .text
                    .as_deref()
                    .is_some_and(|text| text.contains("will be kept"))
            }));
            let elements = app.elements();
            let dialog = elements
                .iter()
                .find(|node| node.key.as_deref() == Some("delete-file-dialog-dialog"))
                .unwrap()
                .rect;
            let summary = elements
                .iter()
                .find(|node| node.key.as_deref() == Some("delete-file-summary"))
                .unwrap()
                .rect;
            assert!(dialog[2] >= 539.0, "{dialog:?}");
            assert!(summary[0] >= dialog[0] + 15.0, "{summary:?} {dialog:?}");
            assert!(
                summary[0] + summary[2] <= dialog[0] + dialog[2] - 15.0,
                "{summary:?} {dialog:?}"
            );
            assert!(
                !app.elements()
                    .into_iter()
                    .find(|node| node.key.as_deref() == Some("delete-confirm"))
                    .unwrap()
                    .disabled
            );
            click_key(&mut app, "delete-cancel");
            assert!(app.state.actions.delete.is_none());
        }
    }

    #[test]
    fn delete_confirmation_requires_acknowledgement_without_a_verified_copy() {
        let mut state = State::new();
        state.fixture_project();
        state.offline = false;
        state.jobs.value.as_mut().unwrap().jobs.clear();
        state.detail.value.as_mut().unwrap().files[0].check = None;
        let mut app = Runtime::new(
            state,
            crate::view::app,
            (1100.0, 760.0),
            Env::new(true, 1.0),
        );
        app.frame(0.0);
        let trigger =
            copy_actions_trigger_key("compressed/example", Side::Local, CopyMenuOrigin::Card);
        click_key(&mut app, &trigger);
        app.settle_all();
        app.frame(0.0);
        click_key(&mut app, &format!("{trigger}-delete"));
        app.settle_all();
        app.frame(0.0);
        assert_eq!(
            app.state.actions.delete.as_ref().unwrap().backup,
            DeleteBackup::Unverified
        );
        assert!(app.find("delete-backup").is_some());
        assert!(
            app.elements()
                .into_iter()
                .find(|node| node.key.as_deref() == Some("delete-confirm"))
                .unwrap()
                .disabled
        );
        app.state.confirm_delete();
        assert!(app.state.actions.delete.is_some());
        assert!(!app.state.actions.busy);
        click_key(&mut app, "delete-ack");
        assert!(app.state.actions.delete.as_ref().unwrap().acknowledged);
        assert!(
            !app.elements()
                .into_iter()
                .find(|node| node.key.as_deref() == Some("delete-confirm"))
                .unwrap()
                .disabled
        );
        click_key(&mut app, "delete-cancel");
        assert!(app.state.actions.delete.is_none());
    }

    #[test]
    fn deletion_warnings_distinguish_missing_unverified_and_unavailable_copies() {
        let mut state = State::new();
        state.fixture_project();
        state.offline = false;
        state.jobs.value.as_mut().unwrap().jobs.clear();
        state.begin_delete("compressed/example", Side::Local);
        assert_eq!(
            state.actions.delete.as_ref().unwrap().backup,
            DeleteBackup::Unverified
        );
        state.actions.delete = None;
        state.detail.value.as_mut().unwrap().files[0].remote = None;
        state.begin_delete("compressed/example", Side::Local);
        assert_eq!(
            state.actions.delete.as_ref().unwrap().backup,
            DeleteBackup::Missing
        );
        state.actions.delete = None;
        state.detail.value.as_mut().unwrap().inventories[0].remote_error =
            Some("Jellyfin is offline".into());
        state.begin_delete("compressed/example", Side::Local);
        assert_eq!(
            state.actions.delete.as_ref().unwrap().backup,
            DeleteBackup::Unavailable
        );
    }

    #[test]
    fn confirmed_deletion_removes_the_copy_and_its_inspector_tab() {
        use std::time::Duration;
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        use tokio::net::TcpListener;

        let mut state = State::new();
        state.fixture_project();
        state.offline = false;
        state.jobs.value.as_mut().unwrap().jobs.clear();
        state.detail.value.as_mut().unwrap().files[0].check = Some(media_client::CopyCheck {
            verified: true,
            checking: false,
        });
        let copy = state.detail.value.as_ref().unwrap().files[0]
            .local
            .clone()
            .unwrap();
        state.inspect("Main feature".into(), Side::Local, copy.clone());
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let listener = runtime.block_on(async { TcpListener::bind("127.0.0.1:0").await.unwrap() });
        let addr = listener.local_addr().unwrap();
        state.client = Some(Client::new(&format!("http://{addr}")).unwrap());
        state.runtime = Some(runtime);
        state.waker = Some(std::sync::Arc::new(|| {}));
        state.begin_delete("compressed/example", Side::Local);
        state.confirm_delete();
        assert!(state.actions.busy);

        state.runtime.as_ref().unwrap().block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                let (stream, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(stream);
                let mut request_line = String::new();
                reader.read_line(&mut request_line).await.unwrap();
                assert_eq!(request_line.trim_end(), "DELETE /api/v1/library/file HTTP/1.1");
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).await.unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).await.unwrap();
                let body = String::from_utf8(body).unwrap();
                assert!(body.contains(r#""side":"local""#), "{body}");
                assert!(body.contains(&copy.path), "{body}");
                assert!(body.contains(r#""revision":"demo""#), "{body}");
                assert!(body.contains(r#""permanent":true"#), "{body}");
                reader
                    .get_mut()
                    .write_all(
                        b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await
                    .unwrap();
            })
            .await
            .unwrap();
        });
        drop(listener);
        let mut tx = Tx::default();
        for _ in 0..100 {
            state.poll(0.0, &mut tx);
            if !state.actions.busy {
                break;
            }
            state.runtime.as_ref().unwrap().block_on(async {
                tokio::time::sleep(Duration::from_millis(10)).await;
            });
        }
        assert!(!state.actions.busy);
        assert!(state.actions.delete.is_none());
        assert!(state.inspections.is_empty());
        let file = &state.detail.value.as_ref().unwrap().files[0];
        assert!(file.local.is_none());
        assert!(file.remote.is_some());
        assert!(
            state
                .actions
                .notices
                .last()
                .is_some_and(|notice| notice.message.starts_with("Deleted local file"))
        );
    }

    #[test]
    fn active_work_blocks_deletion_from_the_menu_and_state() {
        let mut state = State::new();
        state.fixture_project();
        state.offline = false;
        state.jobs.value.as_mut().unwrap().jobs.clear();
        let mut job = Job {
            id: 500,
            label: "VMAF · Example Movie".into(),
            status: "running".into(),
            finished: false,
            percent: 20.0,
            error: None,
            elapsed_seconds: 5.0,
            remaining_seconds: None,
            speed: None,
            bytes: 0,
            transfer_bytes_per_second: None,
            transfer_total_bytes: 0,
            can_pause: false,
            cleaning_up: false,
            transfer_phase: None,
            media: None,
            encode_pass: None,
            queued_at: None,
            ended_at: None,
        };
        job.media = Some(media_client::JobMedia {
            folder: Some("Example Movie (1976)".into()),
            input: None,
            output: Some("compressed/movie/Example Movie (1976)/Example Movie - CRF 18.mp4".into()),
            kind: Some("vmaf".into()),
            browse_path: None,
        });
        state.jobs.value.as_mut().unwrap().jobs.push(job);
        state.begin_delete("compressed/example", Side::Local);
        assert!(state.actions.delete.is_none());
        assert!(
            state
                .actions
                .notices
                .last()
                .is_some_and(|notice| notice.error && notice.message.contains("active job"))
        );
        let mut app = Runtime::new(
            state,
            crate::view::app,
            (1100.0, 760.0),
            Env::new(true, 1.0),
        );
        app.frame(0.0);
        let trigger =
            copy_actions_trigger_key("compressed/example", Side::Local, CopyMenuOrigin::Card);
        click_key(&mut app, &trigger);
        app.settle_all();
        app.frame(0.0);
        assert!(
            app.elements()
                .into_iter()
                .find(|node| node.key.as_deref() == Some(&format!("{trigger}-delete")))
                .unwrap()
                .disabled
        );
    }

    #[test]
    fn failed_deletion_keeps_the_dialog_open_and_offers_refresh() {
        use std::time::Duration;
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        use tokio::net::TcpListener;

        let mut state = State::new();
        state.fixture_project();
        state.offline = false;
        state.jobs.value.as_mut().unwrap().jobs.clear();
        state.detail.value.as_mut().unwrap().files[0].check = Some(media_client::CopyCheck {
            verified: true,
            checking: false,
        });
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let listener = runtime.block_on(async { TcpListener::bind("127.0.0.1:0").await.unwrap() });
        let addr = listener.local_addr().unwrap();
        state.client = Some(Client::new(&format!("http://{addr}")).unwrap());
        state.runtime = Some(runtime);
        state.waker = Some(std::sync::Arc::new(|| {}));
        state.begin_delete("compressed/example", Side::Local);
        state.confirm_delete();

        state.runtime.as_ref().unwrap().block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                let (stream, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(stream);
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).await.unwrap();
                    assert!(!line.is_empty());
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).await.unwrap();
                let message = "Local file changed; refresh the title before deleting it.";
                let response = format!(
                    "HTTP/1.1 409 Conflict\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{message}",
                    message.len()
                );
                reader
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            })
            .await
            .unwrap();
        });
        let mut tx = Tx::default();
        for _ in 0..100 {
            state.poll(0.0, &mut tx);
            if !state.actions.busy {
                break;
            }
            state.runtime.as_ref().unwrap().block_on(async {
                tokio::time::sleep(Duration::from_millis(10)).await;
            });
        }
        assert!(!state.actions.busy);
        let delete = state.actions.delete.as_ref().unwrap();
        assert!(
            delete
                .error
                .as_deref()
                .is_some_and(|error| error.contains("Local file changed"))
        );
        let mut app = Runtime::new(
            state,
            crate::view::app,
            (1100.0, 760.0),
            Env::new(true, 1.0),
        );
        app.frame(0.0);
        assert!(app.find("delete-error").is_some());
        assert!(app.find("delete-refresh").is_some());
        assert!(app.find("delete-confirm").is_none());
        click_key(&mut app, "delete-refresh");
        assert!(app.state.actions.delete.is_none());
    }

    fn cleanup_state(remote_present: bool, job_active: bool) -> State {
        let mut state = State::new();
        state.fixture_project();
        state.offline = false;
        let active = state.jobs.value.as_ref().unwrap().jobs[0].clone();
        state.jobs.value.as_mut().unwrap().jobs.clear();
        if job_active {
            state.jobs.value.as_mut().unwrap().jobs.push(active);
        }
        let detail = state.detail.value.as_mut().unwrap();
        detail.files.clear();
        detail.inventories = vec![
            Inventory {
                tree: Tree::Raw,
                local_folder: "Example Movie (1976)".into(),
                remote_folder: "Example Movie (1976)".into(),
                local_present: true,
                remote_present: false,
                cleanup: Some(FolderCleanup {
                    status: CleanupStatus::Empty,
                    ignored_files: vec![".DS_Store".into()],
                }),
                local_error: None,
                remote_error: None,
                fingerprint: Some("raw-review".into()),
                checking_copies: false,
            },
            Inventory {
                tree: Tree::Compressed,
                local_folder: "Example Movie (1976)".into(),
                remote_folder: "Example Movie (1976)".into(),
                local_present: true,
                remote_present,
                cleanup: Some(FolderCleanup {
                    status: CleanupStatus::Empty,
                    ignored_files: vec!["nested/.DS_Store".into()],
                }),
                local_error: None,
                remote_error: None,
                fingerprint: Some("compressed-review".into()),
                checking_copies: false,
            },
        ];
        state
    }

    fn cleanup_app(state: State, size: (f32, f32)) -> Runtime<State> {
        let mut app = Runtime::new(state, crate::view::app, size, Env::new(true, 1.0));
        app.frame(0.0);
        app.settle_all();
        app.frame(0.0);
        app
    }

    #[test]
    fn empty_folder_banner_opens_cleanup_confirmation_with_ignored_files() {
        let mut app = cleanup_app(cleanup_state(false, false), (1100.0, 760.0));
        assert!(app.find("empty-folders-callout").is_some());
        assert!(app.find("cleanup-folders").is_some());
        click_key(&mut app, "cleanup-folders");
        app.settle_all();
        app.frame(0.0);
        assert!(app.find("cleanup-folders-dialog-dialog").is_some());
        assert!(app.find("cleanup-target-raw").is_some());
        assert!(app.find("cleanup-target-compressed").is_some());
        assert!(app.find("cleanup-confirm").is_some());
        assert!(app.find("cleanup-ack").is_none());
        assert!(app.find("cleanup-ignored-list").is_none());
        assert!(
            app.elements().iter().any(|node| {
                node.key.as_deref() == Some("cleanup-ignored-summary")
                    && node
                        .text
                        .as_deref()
                        .is_some_and(|text| text.contains("2 ignored files"))
            }),
            "ignored file count is missing"
        );
        click_key(&mut app, "cleanup-ignored-toggle");
        app.settle_all();
        app.frame(0.0);
        assert!(app.find("cleanup-ignored-list").is_some());
        let texts: Vec<_> = app
            .elements()
            .into_iter()
            .filter_map(|node| node.text.clone())
            .collect();
        assert!(texts.iter().any(|text| text.contains("Raw · .DS_Store")));
        assert!(
            texts
                .iter()
                .any(|text| text.contains("Compressed · nested/.DS_Store"))
        );
        assert!(
            app.state
                .actions
                .cleanup
                .as_ref()
                .is_some_and(|cleanup| cleanup.ignored_open)
        );
        click_key(&mut app, "cleanup-cancel");
        assert!(app.state.actions.cleanup.is_none());
    }

    #[test]
    fn active_work_hides_cleanup_and_stale_confirmation_requires_refresh() {
        let state = cleanup_state(false, true);
        let mut app = cleanup_app(state, (1100.0, 760.0));
        assert!(app.find("empty-folders-callout").is_none());
        assert!(app.find("cleanup-folders").is_none());
        app.state.begin_cleanup_project();
        assert!(app.state.actions.cleanup.is_none());
        assert!(
            app.state
                .actions
                .notices
                .last()
                .is_some_and(|notice| notice.error && notice.message.contains("active job"))
        );

        let mut state = cleanup_state(false, false);
        state.begin_cleanup_project();
        assert!(state.actions.cleanup.is_some());
        state.detail.value.as_mut().unwrap().inventories[0]
            .cleanup
            .as_mut()
            .unwrap()
            .status = CleanupStatus::Occupied;
        state.confirm_cleanup();
        let cleanup = state.actions.cleanup.as_ref().unwrap();
        assert!(!state.actions.busy);
        assert!(
            cleanup
                .error
                .as_deref()
                .is_some_and(|error| error.contains("changed"))
        );
    }

    #[test]
    fn cleanup_navigation_keeps_projects_with_remote_or_unknown_content() {
        let mut state = cleanup_state(false, false);
        state.begin_cleanup_project();
        let cleanup = state.actions.cleanup.as_ref().unwrap();
        assert!(!state.cleanup_keeps_project(cleanup));

        state.detail.value.as_mut().unwrap().inventories[1].remote_present = true;
        assert!(state.cleanup_keeps_project(cleanup));
        let inventory = &mut state.detail.value.as_mut().unwrap().inventories[1];
        inventory.remote_present = false;
        inventory.remote_error = Some("Jellyfin is unavailable".into());
        assert!(state.cleanup_keeps_project(cleanup));
    }

    #[test]
    fn confirmed_cleanup_posts_trees_and_returns_to_library_when_nothing_remains() {
        use std::time::Duration;
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        use tokio::net::TcpListener;

        let mut state = cleanup_state(false, false);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let listener = runtime.block_on(async { TcpListener::bind("127.0.0.1:0").await.unwrap() });
        let addr = listener.local_addr().unwrap();
        state.client = Some(Client::new(&format!("http://{addr}")).unwrap());
        state.runtime = Some(runtime);
        state.waker = Some(std::sync::Arc::new(|| {}));
        state.begin_cleanup_project();
        state.confirm_cleanup();
        assert!(state.actions.busy);

        state.runtime.as_ref().unwrap().block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                let (stream, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(stream);
                let mut request_line = String::new();
                reader.read_line(&mut request_line).await.unwrap();
                assert_eq!(
                    request_line.trim_end(),
                    "POST /api/v1/library/remove-empty HTTP/1.1"
                );
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).await.unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).await.unwrap();
                let body = String::from_utf8(body).unwrap();
                assert!(body.contains(r#""kind":"movie""#), "{body}");
                assert!(body.contains(r#""folder":"Example Movie (1976)""#), "{body}");
                assert!(body.contains(r#""trees":["raw","compressed"]"#), "{body}");
                reader
                    .get_mut()
                    .write_all(
                        b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await
                    .unwrap();
            })
            .await
            .unwrap();
        });
        drop(listener);
        let mut tx = Tx::default();
        for _ in 0..100 {
            state.poll(0.0, &mut tx);
            if !state.actions.busy {
                break;
            }
            state.runtime.as_ref().unwrap().block_on(async {
                tokio::time::sleep(Duration::from_millis(10)).await;
            });
        }
        assert!(!state.actions.busy);
        assert!(state.actions.cleanup.is_none());
        assert!(state.project.is_none());
        assert!(
            state
                .actions
                .notices
                .last()
                .is_some_and(|notice| notice.message.starts_with("Removed 2 empty local folders"))
        );
    }

    #[test]
    fn failed_cleanup_keeps_the_dialog_open_and_offers_refresh() {
        use std::time::Duration;
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        use tokio::net::TcpListener;

        let mut state = cleanup_state(true, false);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let listener = runtime.block_on(async { TcpListener::bind("127.0.0.1:0").await.unwrap() });
        let addr = listener.local_addr().unwrap();
        state.client = Some(Client::new(&format!("http://{addr}")).unwrap());
        state.runtime = Some(runtime);
        state.waker = Some(std::sync::Arc::new(|| {}));
        state.begin_cleanup_project();
        state.confirm_cleanup();
        state.runtime.as_ref().unwrap().block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                let (stream, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(stream);
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).await.unwrap();
                    assert!(!line.is_empty());
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).await.unwrap();
                let message = "The local folders changed; refresh before trying again.";
                let response = format!(
                    "HTTP/1.1 409 Conflict\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{message}",
                    message.len()
                );
                reader
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            })
            .await
            .unwrap();
        });
        let mut tx = Tx::default();
        for _ in 0..100 {
            state.poll(0.0, &mut tx);
            if !state.actions.busy {
                break;
            }
            state.runtime.as_ref().unwrap().block_on(async {
                tokio::time::sleep(Duration::from_millis(10)).await;
            });
        }
        assert!(!state.actions.busy);
        assert!(
            state
                .actions
                .cleanup
                .as_ref()
                .and_then(|cleanup| cleanup.error.as_deref())
                .is_some_and(|error| error.contains("local folders changed"))
        );
        let mut app = cleanup_app(state, (1100.0, 760.0));
        assert!(app.find("cleanup-error").is_some());
        assert!(app.find("cleanup-refresh").is_some());
        assert!(app.find("cleanup-confirm").is_none());
        click_key(&mut app, "cleanup-refresh");
        assert!(app.state.actions.cleanup.is_none());
    }

    #[test]
    fn library_empty_title_exposes_cleanup_from_overflow_and_right_click_menu() {
        let mut state = State::new();
        state.fixture(false);
        state.offline = false;
        let active_job = state.jobs.value.as_ref().unwrap().jobs[0].clone();
        state.jobs.value.as_mut().unwrap().jobs.clear();
        {
            let title = &mut state.shelves[0].titles.value.as_mut().unwrap()[0];
            title.raw_folder = title.folder.clone();
            title.compressed_folder = title.folder.clone();
            title.raw_cleanup = Some(FolderCleanup {
                status: CleanupStatus::Empty,
                ignored_files: vec![".DS_Store".into()],
            });
            title.compressed_cleanup = Some(FolderCleanup {
                status: CleanupStatus::Empty,
                ignored_files: Vec::new(),
            });
        }
        let mut app = cleanup_app(state, (1100.0, 760.0));
        let card_key = "title-Local drive-Example Movie (1976)";
        let trigger_key = library_menu_trigger_key("Example Movie (1976)");
        let badge_key = "title-empty-Local drive-Example Movie (1976)";
        assert!(app.find(badge_key).is_some());
        let card = app
            .elements()
            .iter()
            .find(|node| node.key.as_deref() == Some(card_key))
            .unwrap()
            .rect;
        let trigger = app
            .elements()
            .iter()
            .find(|node| node.key.as_deref() == Some(trigger_key.as_str()))
            .unwrap()
            .rect;
        assert!(trigger[0] > card[0] + card[2] / 2.0, "{trigger:?} {card:?}");

        click_key(&mut app, &trigger_key);
        app.settle_all();
        app.frame(0.0);
        let cleanup_item = format!("{trigger_key}-cleanup");
        assert!(app.find(&cleanup_item).is_some());
        assert!(
            !app.elements()
                .into_iter()
                .find(|node| node.key.as_deref() == Some(cleanup_item.as_str()))
                .unwrap()
                .disabled
        );
        click_key(&mut app, &cleanup_item);
        app.settle_all();
        app.frame(0.0);
        let cleanup = app.state.actions.cleanup.as_ref().unwrap();
        assert_eq!(cleanup.origin, CleanupOrigin::Library);
        assert_eq!(cleanup.targets.len(), 2);
        assert!(app.find("cleanup-folders-dialog-dialog").is_some());
        click_key(&mut app, "cleanup-cancel");

        let (x, y) = app.find(card_key).unwrap();
        app.secondary_down(x, y);
        app.secondary_up(x, y);
        app.frame(1.0 / 60.0);
        app.settle_all();
        app.frame(0.0);
        assert!(
            app.state
                .actions
                .library_menu
                .as_ref()
                .is_some_and(|menu| menu.point.is_some())
        );
        assert!(app.find(&cleanup_item).is_some());
        app.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        app.frame(1.0 / 60.0);
        assert!(app.state.actions.library_menu.is_none());

        app.state.jobs.value.as_mut().unwrap().jobs.push(active_job);
        app.invalidate();
        app.frame(0.0);
        app.settle_all();
        click_key(&mut app, &trigger_key);
        app.settle_all();
        app.frame(0.0);
        assert!(
            app.elements()
                .into_iter()
                .find(|node| node.key.as_deref() == Some(cleanup_item.as_str()))
                .unwrap()
                .disabled
        );
    }
}
