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

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Title {
    pub folder: String,
    #[serde(default)]
    pub raw: bool,
    #[serde(default)]
    pub compressed: bool,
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
        let status = response.status();
        if !status.is_success() {
            let message = response
                .json::<serde_json::Value>()
                .await
                .ok()
                .and_then(|body| body["error"]["message"].as_str().map(str::to_owned));
            return Err(message.map_or_else(
                || status.to_string(),
                |message| format!("{status}: {message}"),
            ));
        }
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
