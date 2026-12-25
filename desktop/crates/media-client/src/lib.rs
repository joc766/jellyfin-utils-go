use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use web_time::{Instant, SystemTime, UNIX_EPOCH};

use eventsource_stream::Eventsource;
use futures_util::StreamExt;
pub use reqwest::Url;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

pub const DEFAULT_SERVER: &str = "http://jacks-mac-mini:8080";
pub type Result<T> = std::result::Result<T, String>;

pub type ReadResult<T> = std::result::Result<T, ReadError>;

#[derive(Debug)]
pub enum ReadError {
    Transport(String),
    Timeout(String),
    Http {
        status: u16,
        message: String,
        retry_after: Option<Duration>,
    },
    Decode(String),
}

impl ReadError {
    pub fn reached_server(&self) -> bool {
        matches!(self, Self::Http { .. } | Self::Decode(_))
    }

    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Transport(_) | Self::Timeout(_) => Some(Duration::ZERO),
            Self::Http {
                status: 408 | 429 | 500 | 502 | 503 | 504,
                retry_after,
                ..
            } => Some(retry_after.unwrap_or_default()),
            _ => None,
        }
    }

    fn transport(error: reqwest::Error) -> Self {
        let timeout = error.is_timeout();
        let message = error.without_url().to_string();
        if timeout {
            Self::Timeout(message)
        } else {
            Self::Transport(message)
        }
    }
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(message)
            | Self::Timeout(message)
            | Self::Decode(message)
            | Self::Http { message, .. } => f.write_str(message),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Movie,
    Tv,
}

impl Kind {
    pub fn wire(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Tv => "tv",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Local,
    Remote,
}

impl Side {
    fn wire(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Remote => "remote",
        }
    }
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Local => "Local drive",
            Self::Remote => "Jellyfin",
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Tree {
    Raw,
    Compressed,
}

impl Tree {
    pub fn wire(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Compressed => "compressed",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CleanupStatus {
    Empty,
    Occupied,
    Missing,
    Busy,
    Unavailable,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderCleanup {
    pub status: CleanupStatus,
    #[serde(default)]
    pub ignored_files: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Title {
    pub folder: String,
    #[serde(default)]
    pub raw: bool,
    #[serde(default)]
    pub compressed: bool,
    #[serde(default)]
    pub raw_folder: String,
    #[serde(default)]
    pub compressed_folder: String,
    #[serde(default)]
    pub raw_cleanup: Option<FolderCleanup>,
    #[serde(default)]
    pub compressed_cleanup: Option<FolderCleanup>,
    #[serde(default)]
    pub empty: bool,
    #[serde(default)]
    pub artwork_only: bool,
    pub artwork: Option<String>,
    pub thumb: Option<String>,
    pub poster_path: Option<String>,
    #[serde(default)]
    pub has_poster: bool,
    #[serde(default)]
    pub selected_poster: bool,
    #[serde(rename = "VMAF", default)]
    pub vmaf: Vec<Quality>,
}

impl Title {
    pub fn has_tree(&self, tree: Tree) -> bool {
        match tree {
            Tree::Raw => self.raw,
            Tree::Compressed => self.compressed,
        }
    }

    pub fn name(&self) -> &str {
        self.imdb()
            .and_then(|_| self.folder.rsplit_once('['))
            .map_or(&self.folder, |(name, _)| name.trim_end())
    }

    pub fn imdb(&self) -> Option<String> {
        imdb_id(&self.folder)
    }
}

pub fn imdb_id(folder: &str) -> Option<String> {
    let (_, tag) = folder.strip_suffix(']')?.rsplit_once('[')?;
    let tag = tag.to_ascii_lowercase();
    let id = tag.strip_prefix("imdbid-").unwrap_or(&tag);
    let digits = id.strip_prefix("tt")?;
    ((5..=12).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| id.to_owned())
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Quality {
    #[serde(default)]
    pub score: f64,
    #[serde(default)]
    pub full: bool,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub rate: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub start: f64,
    #[serde(default)]
    pub duration: f64,
    #[serde(default)]
    pub frames: u64,
    #[serde(default)]
    pub tested: i64,
    #[serde(default)]
    pub raw: String,
    #[serde(default)]
    pub output: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Catalog {
    pub movies: Option<Vec<Movie>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Movie {
    pub folder: String,
    pub title: String,
    #[serde(rename = "IMDb")]
    pub imdb: String,
    pub year: Option<String>,
    pub runtime: Option<String>,
    pub genre: Option<String>,
    pub director: Option<String>,
    pub files: Option<HashMap<String, MovieFile>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct MovieFile {
    pub raw_bytes: Option<u64>,
    pub output_bytes: Option<u64>,
    pub raw_revision: Option<String>,
    pub output_revision: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct MissingCopies {
    pub raw: usize,
    pub compressed: usize,
}

impl MissingCopies {
    pub fn count(&self, tree: Tree) -> usize {
        match tree {
            Tree::Raw => self.raw,
            Tree::Compressed => self.compressed,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Detail {
    pub inventories: Vec<Inventory>,
    pub files: Vec<TitleFile>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    pub tree: Tree,
    #[serde(default)]
    pub local_folder: String,
    #[serde(default)]
    pub remote_folder: String,
    #[serde(default)]
    pub local_present: bool,
    #[serde(default)]
    pub remote_present: bool,
    #[serde(default)]
    pub cleanup: Option<FolderCleanup>,
    pub local_error: Option<String>,
    pub remote_error: Option<String>,
    pub fingerprint: Option<String>,
    #[serde(default)]
    pub checking_copies: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct TitleFile {
    pub id: String,
    pub tree: Tree,
    pub name: String,
    pub local: Option<FileCopy>,
    pub remote: Option<FileCopy>,
    pub source: Option<Source>,
    pub check: Option<CopyCheck>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Source {
    pub kind: String,
    pub path: Option<String>,
    #[serde(rename = "fileId")]
    pub file_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct CopyCheck {
    pub verified: bool,
    pub checking: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct FileCopy {
    pub path: String,
    #[serde(rename = "Name", default)]
    pub name: String,
    #[serde(rename = "Revision")]
    pub revision: String,
    #[serde(rename = "Bytes")]
    pub bytes: u64,
    #[serde(rename = "Modified", default)]
    pub modified: i64,
    #[serde(rename = "Tag")]
    pub tag: Option<Tag>,
    #[serde(rename = "VMAF", default)]
    pub vmaf: Vec<Quality>,
    #[serde(rename = "ReadOnly", default)]
    pub read_only: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Tag {
    pub role: String,
    pub label: String,
    pub version: Option<String>,
    pub height: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct FileInfo {
    pub revision: String,
    pub probe: Option<Probe>,
    pub probe_error: Option<String>,
    pub encoding: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
pub struct Probe {
    #[serde(default)]
    pub streams: Vec<Stream>,
    pub format: Option<Format>,
}

#[derive(Debug, Deserialize)]
pub struct Format {
    pub format_name: Option<String>,
    pub duration: Option<String>,
    pub bit_rate: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Stream {
    pub index: u32,
    pub codec_type: String,
    pub codec_name: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub channels: Option<u32>,
    pub channel_layout: Option<String>,
    pub bit_rate: Option<String>,
    pub sample_rate: Option<String>,
    pub tags: Option<StreamTags>,
}

#[derive(Debug, Deserialize)]
pub struct StreamTags {
    #[serde(alias = "LANGUAGE")]
    pub language: Option<String>,
    #[serde(alias = "TITLE")]
    pub title: Option<String>,
}

impl FileCopy {
    pub fn is_video(&self) -> bool {
        self.path.rsplit_once('.').is_some_and(|(_, extension)| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "mkv" | "mp4" | "mov" | "m2ts" | "vob" | "ts" | "avi" | "mpeg" | "mpg"
            )
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobPage {
    pub jobs: Vec<Job>,
    pub next_before_id: Option<u64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: u64,
    pub label: String,
    pub status: String,
    pub finished: bool,
    pub percent: f64,
    pub error: Option<String>,
    #[serde(default)]
    pub elapsed_seconds: f64,
    pub remaining_seconds: Option<f64>,
    pub speed: Option<String>,
    #[serde(default)]
    pub bytes: u64,
    pub transfer_bytes_per_second: Option<f64>,
    #[serde(default)]
    pub transfer_total_bytes: u64,
    #[serde(default)]
    pub can_pause: bool,
    #[serde(default)]
    pub cleaning_up: bool,
    pub transfer_phase: Option<String>,
    pub media: Option<JobMedia>,
    pub encode_pass: Option<u8>,
    pub queued_at: Option<i64>,
    pub ended_at: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Submission {
    pub job_ids: Vec<u64>,
}

#[derive(Deserialize)]
pub struct RenamedFile {
    pub path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct OmdbMatch {
    pub title: String,
    pub year: String,
    #[serde(rename = "imdbID")]
    pub imdb: String,
    pub poster: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct GalleryImage {
    #[serde(rename = "file_path")]
    pub path: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ArtworkSelection {
    pub poster: String,
    pub thumb: String,
    #[serde(default)]
    pub has_poster: bool,
    #[serde(default)]
    pub has_thumb: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ArtworkUpload {
    #[serde(default)]
    pub uploaded: bool,
    #[serde(default)]
    pub destination: String,
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default)]
    pub replace: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct JobMedia {
    pub folder: Option<String>,
    pub input: Option<String>,
    pub output: Option<String>,
    pub kind: Option<String>,
    pub browse_path: Option<String>,
}

#[derive(Debug)]
pub enum JobAction {
    Pause(u64),
    Resume(u64),
    Cancel(u64),
    Reorder { before: Vec<u64>, after: Vec<u64> },
}

#[derive(Clone)]
pub struct Client {
    base: Url,
    http: reqwest::Client,
}

impl Client {
    pub fn new(server: &str) -> Result<Self> {
        let mut base = Url::parse(server).map_err(|e| format!("Invalid server URL: {e}"))?;
        if !matches!(base.scheme(), "http" | "https")
            || base.host().is_none()
            || !base.username().is_empty()
            || base.password().is_some()
            || base.query().is_some()
            || base.fragment().is_some()
            || !matches!(base.path().trim_end_matches('/'), "" | "/api/v1")
        {
            return Err(
                "Use a Media Manager HTTP(S) server URL, optionally ending in /api/v1".into(),
            );
        }
        base.set_path("/api/v1/");
        let builder = reqwest::Client::builder();
        #[cfg(not(target_arch = "wasm32"))]
        let builder = builder
            .connect_timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none());
        let http = builder.build().map_err(|e| e.to_string())?;
        Ok(Self { base, http })
    }

    fn url(&self, route: &str, query: &[(&str, &str)]) -> Url {
        let mut url = self.base.join(route).expect("static v1 route");
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        url
    }

    async fn get<T: DeserializeOwned>(&self, route: &str, query: &[(&str, &str)]) -> Result<T> {
        self.read(route, query, 0)
            .await
            .map_err(|error| error.to_string())
    }

    async fn read<T: DeserializeOwned>(
        &self,
        route: &str,
        query: &[(&str, &str)],
        attempt: u8,
    ) -> ReadResult<T> {
        static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);
        let id = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
        let started = Instant::now();
        let result = self.read_response(route, query, id).await;
        if std::env::var_os("MEDIA_REQUEST_TIMINGS").is_some() {
            let outcome = match &result {
                Ok(_) => "ok",
                Err(ReadError::Transport(_)) => "transport",
                Err(ReadError::Timeout(_)) => "timeout",
                Err(ReadError::Http { .. }) => "http",
                Err(ReadError::Decode(_)) => "decode",
            };
            let operation = match route {
                "jobs" | "library/title" | "library/titles" => route,
                _ => "api read",
            };
            eprintln!(
                "request={id} operation={operation} attempt={} elapsed_ms={} outcome={outcome}",
                attempt + 1,
                started.elapsed().as_millis()
            );
        }
        result
    }

    async fn read_response<T: DeserializeOwned>(
        &self,
        route: &str,
        query: &[(&str, &str)],
        id: u64,
    ) -> ReadResult<T> {
        let response = self
            .http
            .get(self.url(route, query))
            .header("X-Request-ID", id)
            .timeout(Duration::from_secs(18))
            .send()
            .await
            .map_err(ReadError::transport)?;
        if !response.status().is_success() {
            let status = response.status().as_u16();
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| {
                    value.parse().ok().map(Duration::from_secs).or_else(|| {
                        let date = httpdate::parse_http_date(value).ok()?;
                        let until = date.duration_since(std::time::UNIX_EPOCH).ok()?;
                        Some(
                            until.saturating_sub(
                                SystemTime::now()
                                    .duration_since(UNIX_EPOCH)
                                    .unwrap_or_default(),
                            ),
                        )
                    })
                });
            let message = checked(response).await.unwrap_err();
            return Err(ReadError::Http {
                status,
                message,
                retry_after,
            });
        }
        response.json().await.map_err(|error| {
            if error.is_decode() {
                ReadError::Decode("Invalid server response".into())
            } else {
                ReadError::transport(error)
            }
        })
    }

    pub async fn titles(&self, kind: Kind, side: Side) -> Result<Vec<Title>> {
        self.read_titles(kind, side, 0)
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn read_titles(&self, kind: Kind, side: Side, attempt: u8) -> ReadResult<Vec<Title>> {
        self.read(
            "library/titles",
            &[("kind", kind.wire()), ("side", side.wire())],
            attempt,
        )
        .await
    }

    pub async fn title(&self, kind: Kind, folder: &str) -> Result<Detail> {
        self.get(
            "library/title",
            &[("kind", kind.wire()), ("folder", folder)],
        )
        .await
    }

    pub async fn compare_title(&self, kind: Kind, folder: &str) -> Result<Detail> {
        self.read_comparison(kind, folder, false, 0)
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn read_comparison(
        &self,
        kind: Kind,
        folder: &str,
        fresh: bool,
        attempt: u8,
    ) -> ReadResult<Detail> {
        self.read(
            "library/title",
            &[
                ("kind", kind.wire()),
                ("folder", folder),
                ("compareCopies", "true"),
                ("freshFolders", if fresh { "true" } else { "false" }),
            ],
            attempt,
        )
        .await
    }

    async fn post(
        &self,
        route: &str,
        query: &[(&str, &str)],
        data: Value,
        write: bool,
    ) -> Result<reqwest::Response> {
        let response = self
            .http
            .post(self.url(route, query))
            .json(&data)
            .timeout(Duration::from_secs(35))
            .send()
            .await
            .map_err(|e| {
                if write {
                    format!(
                        "Outcome unknown. Refresh before trying again: {}",
                        e.without_url()
                    )
                } else {
                    e.without_url().to_string()
                }
            })?;
        if write && response.status().is_server_error() {
            return Err(format!(
                "Outcome unknown. Refresh before trying again ({}).",
                response.status()
            ));
        }
        checked(response).await
    }

    async fn submit(&self, route: &str, data: Value) -> Result<Submission> {
        let result: Submission = self
            .post(route, &[], data, true)
            .await?
            .json()
            .await
            .map_err(|e| format!("Outcome unknown. Check the queue: {}", e.without_url()))?;
        if result.job_ids.is_empty() {
            return Err("Outcome unknown. Check the queue for the submitted job.".into());
        }
        Ok(result)
    }

    pub async fn edit_version(&self, file: &FileCopy, tag: &str) -> Result<RenamedFile> {
        self.post(
            "library/version-tag",
            &[],
            json!({
                "path": file.path, "revision": file.revision, "tag": tag
            }),
            true,
        )
        .await?
        .json()
        .await
        .map_err(|e| format!("Outcome unknown. Refresh the title: {}", e.without_url()))
    }

    pub async fn delete_file(&self, side: Side, file: &FileCopy) -> Result<()> {
        let response = self
            .http
            .delete(self.url("library/file", &[]))
            .json(&json!({
                "side": side.wire(), "path": file.path,
                "revision": file.revision, "permanent": true
            }))
            .timeout(Duration::from_secs(25))
            .send()
            .await
            .map_err(|e| {
                format!(
                    "Outcome unknown. Refresh the project before trying again: {}",
                    e.without_url()
                )
            })?;
        if response.status().is_server_error() {
            return Err(format!(
                "Outcome unknown. Refresh the project before trying again ({}).",
                response.status()
            ));
        }
        checked(response).await?;
        Ok(())
    }

    pub async fn remove_empty_folders(
        &self,
        kind: Kind,
        folder: &str,
        trees: &[Tree],
    ) -> Result<()> {
        let trees: Vec<_> = trees.iter().map(|tree| tree.wire()).collect();
        self.post(
            "library/remove-empty",
            &[],
            json!({ "kind": kind.wire(), "folder": folder, "trees": trees }),
            true,
        )
        .await?;
        Ok(())
    }

    pub async fn upload(
        &self,
        kind: Kind,
        inventory: &Inventory,
        file: &FileCopy,
        destination: &str,
        replacement: Option<&FileCopy>,
    ) -> Result<Submission> {
        let fingerprint = inventory
            .fingerprint
            .as_deref()
            .ok_or("Refresh the file comparison before uploading")?;
        self.submit(
            "movies/transfer",
            json!({
                "folder": inventory.local_folder, "remoteFolder": inventory.remote_folder,
                "library": kind.wire(), "tree": inventory.tree.wire(), "fingerprint": fingerprint,
                "files": [{
                    "name": file.name, "destinationName": destination,
                    "replaceRevision": replacement.map(|copy| copy.revision.as_str()).unwrap_or("")
                }]
            }),
        )
        .await
    }

    pub async fn download(&self, file: &FileCopy, destination: &str) -> Result<Submission> {
        self.submit(
            "remote/download",
            json!({
                "path": file.path, "revision": file.revision, "localPath": destination
            }),
        )
        .await
    }

    pub async fn test_vmaf(
        &self,
        raw: &FileCopy,
        output: &FileCopy,
        full: bool,
    ) -> Result<Submission> {
        self.submit(
            "vmaf",
            json!({
                "raw": raw.path, "rawRevision": raw.revision,
                "output": output.path, "outputRevision": output.revision, "full": full
            }),
        )
        .await
    }

    pub async fn omdb_search(&self, kind: Kind, query: &str) -> Result<Vec<OmdbMatch>> {
        self.post(
            "omdb/search",
            &[],
            json!({"query": query, "type": omdb_kind(kind)}),
            false,
        )
        .await?
        .json()
        .await
        .map_err(|e| e.without_url().to_string())
    }

    pub fn omdb_artwork(&self, kind: Kind, imdb: &str) -> Url {
        self.url("omdb/artwork", &[("kind", omdb_kind(kind)), ("imdb", imdb)])
    }

    pub async fn tmdb_gallery(
        &self,
        kind: Kind,
        imdb: &str,
        art: &str,
    ) -> Result<Vec<GalleryImage>> {
        self.get(
            "tmdb/gallery",
            &[("kind", kind.wire()), ("imdb", imdb), ("art", art)],
        )
        .await
    }

    pub async fn artwork_selection(&self, imdb: &str) -> Result<ArtworkSelection> {
        self.get("tmdb/selection", &[("imdb", imdb)]).await
    }

    pub fn saved_artwork_urls(&self, imdb: &str, art: &str, path: Option<&str>) -> Vec<Url> {
        let mut urls = vec![self.url("library/poster", &[("imdb", imdb), ("art", art)])];
        if art == "poster" {
            urls.push(self.url("library/poster", &[("imdb", imdb)]));
        }
        if let Some(path) = path {
            urls.push(self.url(
                "tmdb/artwork",
                &[("imdb", imdb), ("art", art), ("path", path)],
            ));
        }
        urls
    }

    pub fn gallery_image(&self, art: &str, path: &str) -> Url {
        self.url("tmdb/thumbnail", &[("art", art), ("path", path)])
    }

    pub async fn save_artwork(
        &self,
        kind: Kind,
        imdb: &str,
        art: &str,
        path: Option<&str>,
    ) -> Result<()> {
        match path {
            Some(path) => {
                self.post(
                    "tmdb/gallery",
                    &[("kind", kind.wire()), ("imdb", imdb), ("art", art)],
                    json!({"path": path}),
                    true,
                )
                .await?
            }
            None => {
                self.post(
                    "library/poster",
                    &[],
                    json!({"imdb": imdb, "kind": omdb_kind(kind), "art": art}),
                    true,
                )
                .await?
            }
        };
        Ok(())
    }

    pub async fn artwork_status(
        &self,
        kind: Kind,
        folder: &str,
        art: &str,
    ) -> Result<ArtworkUpload> {
        self.get(
            "library/poster-status",
            &[("kind", kind.wire()), ("folder", folder), ("art", art)],
        )
        .await
    }

    pub async fn upload_artwork(
        &self,
        kind: Kind,
        folder: &str,
        art: &str,
        status: &ArtworkUpload,
    ) -> Result<Submission> {
        self.submit(
            "library/poster-upload",
            json!({
                "kind": kind.wire(), "folder": folder, "art": art,
                "fingerprint": status.fingerprint, "replace": status.replace
            }),
        )
        .await
    }

    pub async fn movies(&self) -> Result<Catalog> {
        self.get("movies", &[]).await
    }

    pub async fn file_info(&self, side: Side, copy: &FileCopy, refresh: bool) -> Result<FileInfo> {
        let url = self.url("media/info", &[("side", side.wire()), ("path", &copy.path)]);
        let mut run_probe = refresh;
        loop {
            let request = if run_probe {
                self.http.post(url.clone())
            } else {
                self.http.get(url.clone())
            };
            let response = request
                .timeout(Duration::from_secs(22))
                .send()
                .await
                .map_err(|e| e.without_url().to_string())?;
            let info: FileInfo = checked(response)
                .await?
                .json()
                .await
                .map_err(|e| format!("Invalid file information: {}", e.without_url()))?;
            if info.revision != copy.revision {
                return Err(
                    "File changed. Refresh the project and reopen file information.".into(),
                );
            }
            if run_probe
                || side == Side::Local
                || info.probe.is_some()
                || info.probe_error.is_some()
            {
                return Ok(info);
            }
            run_probe = true;
        }
    }

    pub async fn local_only(&self, kind: Kind) -> Result<HashMap<String, MissingCopies>> {
        self.get("library/local-only", &[("kind", kind.wire())])
            .await
    }

    pub async fn jobs(&self) -> Result<JobPage> {
        self.read_jobs(0).await.map_err(|error| error.to_string())
    }

    pub async fn read_jobs(&self, attempt: u8) -> ReadResult<JobPage> {
        self.read("jobs", &[], attempt).await
    }

    pub async fn job(&self, id: u64) -> Result<Job> {
        self.get(&format!("jobs/{id}"), &[]).await
    }

    pub async fn history(&self, before: Option<u64>) -> Result<JobPage> {
        match before {
            Some(id) => {
                self.get("jobs/history", &[("beforeId", &id.to_string())])
                    .await
            }
            None => self.get("jobs/history", &[]).await,
        }
    }

    pub async fn job_action(&self, action: &JobAction) -> Result<()> {
        let post = |id, verb| self.http.post(self.url(&format!("jobs/{id}/{verb}"), &[]));
        let request = match action {
            JobAction::Pause(id) => post(id, "pause"),
            JobAction::Resume(id) => post(id, "resume"),
            JobAction::Cancel(id) => self.http.delete(self.url(&format!("jobs/{id}"), &[])),
            JobAction::Reorder { before, after } => self
                .http
                .put(self.url("jobs/order", &[]))
                .json(&serde_json::json!({ "before": before, "after": after })),
        };
        let response = request
            .timeout(Duration::from_secs(15))
            .send()
            .await
            .map_err(|e| format!("Could not confirm the queue change: {}", e.without_url()))?;
        checked(response).await?;
        Ok(())
    }

    pub fn poster_urls(&self, title: &Title, side: Side) -> Vec<Url> {
        let mut urls = Vec::new();
        let cached = title
            .imdb()
            .filter(|_| title.has_poster)
            .map(|id| self.url("library/poster", &[("imdb", &id)]));
        if let Some((id, path)) = title.imdb().zip(title.poster_path.as_deref()) {
            urls.push(self.url(
                "tmdb/artwork",
                &[("imdb", &id), ("art", "poster"), ("path", path)],
            ));
        }
        if title.selected_poster
            && let Some(url) = &cached
        {
            urls.push(url.clone());
        }
        if let Some(path) = &title.artwork {
            urls.push(self.url("library/artwork", &[("side", side.wire()), ("path", path)]));
        }
        if !title.selected_poster
            && let Some(url) = cached
        {
            urls.push(url);
        }
        urls
    }

    pub fn job_poster_urls(&self, title: &Title, side: Option<Side>, folder: &str) -> Vec<Url> {
        let mut urls = side
            .map(|side| self.poster_urls(title, side))
            .unwrap_or_default();
        if let Some(id) = imdb_id(folder) {
            let fallback = self.url("library/poster", &[("imdb", &id), ("art", "poster")]);
            if !urls.contains(&fallback) {
                urls.push(fallback);
            }
        } else if urls.is_empty() {
            urls.push(self.url("movies/poster", &[("folder", folder)]));
        }
        urls
    }

    pub fn thumb_urls(&self, title: &Title, side: Side) -> Vec<Url> {
        let mut urls = Vec::new();
        if let Some(id) = title.imdb() {
            urls.push(self.url("library/poster", &[("imdb", &id), ("art", "thumb")]));
        }
        if let Some(path) = &title.thumb {
            urls.push(self.url("library/artwork", &[("side", side.wire()), ("path", path)]));
        }
        urls
    }

    pub async fn poster_bytes(&self, url: Url) -> Result<Vec<u8>> {
        const LIMIT: usize = 12 * 1024 * 1024;
        let response = self
            .http
            .get(url)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| e.without_url().to_string())?;
        let mut bytes = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| e.without_url().to_string())?;
            if bytes.len() + chunk.len() > LIMIT {
                return Err("Poster exceeds the download limit".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    pub async fn watch_job(&self, id: u64, mut update: impl FnMut(Job)) -> Result<()> {
        let request = self
            .http
            .get(self.url(&format!("jobs/{id}/events"), &[]))
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .send();
        #[cfg(not(target_arch = "wasm32"))]
        let response = tokio::time::timeout(Duration::from_secs(10), request)
            .await
            .map_err(|_| "Timed out opening the job event stream".to_owned())?;
        #[cfg(target_arch = "wasm32")]
        let response = match futures_util::future::select(
            std::pin::pin!(request),
            gloo_timers::future::TimeoutFuture::new(10_000),
        )
        .await
        {
            futures_util::future::Either::Left((response, _)) => response,
            futures_util::future::Either::Right(_) => {
                return Err("Timed out opening the job event stream".into());
            }
        };
        let response = response
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| e.without_url().to_string())?;
        let mut events = response.bytes_stream().eventsource();
        while let Some(event) = events.next().await {
            let event = event.map_err(|e| e.to_string())?;
            if event.event == "progress" {
                let job: Job = serde_json::from_str(&event.data).map_err(|e| e.to_string())?;
                let finished = job.finished;
                update(job);
                if finished {
                    break;
                }
            }
        }
        Ok(())
    }

    pub fn media_url(&self, side: Side, copy: &FileCopy) -> Url {
        self.url(
            "media/play",
            &[
                ("side", side.wire()),
                ("path", &copy.path),
                ("revision", &copy.revision),
            ],
        )
    }

    pub fn web_url(&self) -> String {
        self.base.join("/").expect("server origin").to_string()
    }
}

fn omdb_kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Movie => "movie",
        Kind::Tv => "series",
    }
}

async fn checked(response: reqwest::Response) -> Result<reqwest::Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let message = response.text().await.ok().and_then(|body| {
        if let Ok(value) = serde_json::from_str::<Value>(&body) {
            return value["error"]["message"].as_str().map(str::to_owned);
        }
        let body = body.trim();
        (!body.is_empty() && !body.starts_with('<')).then(|| body.chars().take(500).collect())
    });
    Err(message.map_or_else(
        || status.to_string(),
        |message| format!("{status}: {message}"),
    ))
}
