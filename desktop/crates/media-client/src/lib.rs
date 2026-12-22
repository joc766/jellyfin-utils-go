use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use reqwest::Url;
use serde::{Deserialize, de::DeserializeOwned};

pub const DEFAULT_SERVER: &str = "http://jacks-mac-mini:8080";
pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Movie,
    Tv,
}

impl Kind {
    fn wire(self) -> &'static str {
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
    pub artwork_only: bool,
    pub artwork: Option<String>,
    pub poster_path: Option<String>,
    #[serde(default)]
    pub has_poster: bool,
    #[serde(default)]
    pub selected_poster: bool,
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

    fn imdb(&self) -> Option<String> {
        let (_, tag) = self.folder.strip_suffix(']')?.rsplit_once('[')?;
        let tag = tag.to_ascii_lowercase();
        let id = tag.strip_prefix("imdbid-").unwrap_or(&tag);
        let digits = id.strip_prefix("tt")?;
        ((5..=12).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| id.to_owned())
    }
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

#[derive(Debug, Deserialize)]
pub struct Detail {
    pub inventories: Vec<Inventory>,
    pub files: Vec<TitleFile>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    pub tree: Tree,
    pub local_error: Option<String>,
    pub remote_error: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct TitleFile {
    pub id: String,
    pub tree: Tree,
    pub name: String,
    pub local: Option<FileCopy>,
    pub remote: Option<FileCopy>,
    pub source: Option<Source>,
}

#[derive(Debug, Deserialize)]
pub struct Source {
    pub kind: String,
    pub path: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct FileCopy {
    pub path: String,
    #[serde(rename = "Revision")]
    pub revision: String,
    #[serde(rename = "Bytes")]
    pub bytes: u64,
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: u64,
    pub label: String,
    pub status: String,
    pub finished: bool,
    pub percent: f64,
    pub error: Option<String>,
    pub remaining_seconds: Option<f64>,
    pub transfer_bytes_per_second: Option<f64>,
    #[serde(default)]
    pub can_pause: bool,
    #[serde(default)]
    pub cleaning_up: bool,
    pub transfer_phase: Option<String>,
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
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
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
        let response = self
            .http
            .get(self.url(route, query))
            .timeout(Duration::from_secs(18))
            .send()
            .await
            .map_err(|e| e.without_url().to_string())?;
        let response = checked(response).await?;
        response
            .json()
            .await
            .map_err(|e| format!("Invalid {route} response: {}", e.without_url()))
    }

    pub async fn titles(&self, kind: Kind, side: Side) -> Result<Vec<Title>> {
        self.get(
            "library/titles",
            &[("kind", kind.wire()), ("side", side.wire())],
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

    pub async fn local_only(&self, kind: Kind) -> Result<HashMap<String, MissingCopies>> {
        self.get("library/local-only", &[("kind", kind.wire())])
            .await
    }

    pub async fn jobs(&self) -> Result<JobPage> {
        self.get("jobs", &[]).await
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
        let response = tokio::time::timeout(
            Duration::from_secs(10),
            self.http
                .get(self.url(&format!("jobs/{id}/events"), &[]))
                .header(reqwest::header::ACCEPT, "text/event-stream")
                .send(),
        )
        .await
        .map_err(|_| "Timed out opening the job event stream".to_owned())?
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

async fn checked(response: reqwest::Response) -> Result<reqwest::Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let message = response
        .json::<serde_json::Value>()
        .await
        .ok()
        .and_then(|body| body["error"]["message"].as_str().map(str::to_owned));
    Err(message.map_or_else(
        || status.to_string(),
        |message| format!("{status}: {message}"),
    ))
}
