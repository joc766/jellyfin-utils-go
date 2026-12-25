use std::collections::HashMap;
use std::fs;
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime};
use web_time::Instant;

use media_client::Url;
use rune::Pixels;
use tokio::sync::Mutex;

#[cfg(not(target_arch = "wasm32"))]
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone)]
pub struct ImageCache {
    inner: Arc<Inner>,
}

struct Inner {
    dir: Option<PathBuf>,
    flights: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    decoded: StdMutex<HashMap<String, Decoded>>,
}

struct Decoded {
    pixels: Pixels,
    stored: Instant,
}

const DECODED_CACHE_CAPACITY: usize = 512;

impl ImageCache {
    pub fn new() -> Self {
        #[cfg(target_arch = "wasm32")]
        return Self::with_directory(None);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dir = std::env::var_os("MEDIA_MANAGER_CACHE_DIR")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(default_cache_dir);
            Self::at(dir)
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn at(dir: PathBuf) -> Self {
        Self::with_directory(Some(dir))
    }

    fn with_directory(dir: Option<PathBuf>) -> Self {
        Self {
            inner: Arc::new(Inner {
                dir,
                flights: Mutex::new(HashMap::new()),
                decoded: StdMutex::new(HashMap::new()),
            }),
        }
    }

    #[cfg(test)]
    pub fn disabled() -> Self {
        Self::with_directory(None)
    }

    pub fn decoded(&self, url: &Url, size: (u32, u32)) -> Option<Pixels> {
        let key = decoded_key(url, size);
        let mut decoded = self.inner.decoded.lock().ok()?;
        if let Some(entry) = decoded.get(&key)
            && entry.stored.elapsed() <= ttl(url)
        {
            return Some(entry.pixels.clone());
        }
        decoded.remove(&key);
        None
    }

    pub fn store_decoded(&self, url: &Url, size: (u32, u32), pixels: &Pixels) {
        let Ok(mut decoded) = self.inner.decoded.lock() else {
            return;
        };
        if decoded.len() >= DECODED_CACHE_CAPACITY {
            decoded
                .retain(|_, entry| entry.stored.elapsed() <= Duration::from_secs(7 * 24 * 60 * 60));
            if decoded.len() >= DECODED_CACHE_CAPACITY
                && let Some(oldest) = decoded
                    .iter()
                    .min_by_key(|(_, entry)| entry.stored)
                    .map(|(key, _)| key.clone())
            {
                decoded.remove(&oldest);
            }
        }
        decoded.insert(
            decoded_key(url, size),
            Decoded {
                pixels: pixels.clone(),
                stored: Instant::now(),
            },
        );
    }

    #[cfg(test)]
    pub fn dir(&self) -> Option<&Path> {
        self.inner.dir.as_deref()
    }

    pub fn read(&self, url: &Url) -> Option<Vec<u8>> {
        let path = self.path(url)?;
        let modified = fs::metadata(&path).ok()?.modified().ok()?;
        let age = SystemTime::now()
            .duration_since(modified)
            .unwrap_or(Duration::ZERO);
        if age > ttl(url) {
            let _ = fs::remove_file(path);
            return None;
        }
        let bytes = fs::read(path).ok()?;
        (!bytes.is_empty()).then_some(bytes)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn write(&self, url: &Url, bytes: &[u8]) {
        let Some(path) = self.path(url) else {
            return;
        };
        let Some(dir) = path.parent() else {
            return;
        };
        if fs::create_dir_all(dir).is_err() {
            return;
        }
        let nonce = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temporary = dir.join(format!(
            ".{}.{}.{}.tmp",
            path.file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("image"),
            std::process::id(),
            nonce
        ));
        if fs::write(&temporary, bytes).is_err() {
            let _ = fs::remove_file(&temporary);
            return;
        }
        if fs::rename(&temporary, &path).is_err() {
            let _ = fs::remove_file(&temporary);
        }
    }

    pub fn remove(&self, url: &Url) {
        if let Some(path) = self.path(url) {
            let _ = fs::remove_file(path);
        }
    }

    pub async fn invalidate(&self, url: &Url) {
        let flight = self.flight(url).await;
        let _guard = flight.lock().await;
        let prefix = format!("{}:", url.as_str());
        if let Ok(mut decoded) = self.inner.decoded.lock() {
            decoded.retain(|key, _| !key.starts_with(&prefix));
        }
        self.remove(url);
    }

    pub async fn flight(&self, url: &Url) -> Arc<Mutex<()>> {
        self.inner
            .flights
            .lock()
            .await
            .entry(url.as_str().to_owned())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    fn path(&self, url: &Url) -> Option<PathBuf> {
        let dir = self.inner.dir.as_ref()?;
        Some(dir.join(format!("{}.img", cache_key(url.as_str()))))
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn default_cache_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = &home {
            return home
                .join("Library")
                .join("Caches")
                .join("jellyfin-utils")
                .join("media-manager")
                .join("images");
        }
    }
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(xdg)
            .join("jellyfin-utils")
            .join("media-manager")
            .join("images");
    }
    if let Some(home) = home {
        return home
            .join(".cache")
            .join("jellyfin-utils")
            .join("media-manager")
            .join("images");
    }
    std::env::temp_dir()
        .join("jellyfin-utils")
        .join("media-manager")
        .join("images")
}

fn ttl(url: &Url) -> Duration {
    if url.path().ends_with("/library/artwork") {
        Duration::from_secs(5 * 60)
    } else if url.path().ends_with("/library/poster") {
        Duration::from_secs(60 * 60)
    } else if url.path().ends_with("/tmdb/artwork") {
        Duration::from_secs(7 * 24 * 60 * 60)
    } else {
        Duration::from_secs(60 * 60)
    }
}

fn decoded_key(url: &Url, size: (u32, u32)) -> String {
    format!("{}:{}x{}", url.as_str(), size.0, size.1)
}

// Stable across restarts, unlike std's DefaultHasher.
fn cache_key(value: &str) -> String {
    let (mut forward, mut backward) = (0xcbf29ce484222325u64, 0x84222325cbf29ce4u64);
    for byte in value.bytes() {
        forward ^= u64::from(byte);
        forward = forward.wrapping_mul(0x100000001b3);
    }
    for byte in value.bytes().rev() {
        backward ^= u64::from(byte);
        backward = backward.wrapping_mul(0x100000001b3);
    }
    format!("{forward:016x}{backward:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_cache() -> (ImageCache, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "media-manager-image-cache-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        (ImageCache::at(dir.clone()), dir)
    }

    #[test]
    fn saves_and_reuses_images_by_url() {
        let (cache, dir) = temp_cache();
        let first =
            Url::parse("http://server:8080/api/v1/library/poster?imdb=tt0000001&art=poster")
                .unwrap();
        let second =
            Url::parse("http://server:8080/api/v1/library/poster?imdb=tt0000002&art=poster")
                .unwrap();
        assert!(cache.read(&first).is_none());
        cache.write(&first, b"first");
        cache.write(&second, b"second");
        assert_eq!(cache.read(&first).as_deref(), Some(b"first".as_slice()));
        assert_eq!(cache.read(&second).as_deref(), Some(b"second".as_slice()));
        assert_ne!(cache.path(&first), cache.path(&second));
        assert!(fs::read_dir(&dir).unwrap().any(|entry| {
            entry
                .unwrap()
                .path()
                .extension()
                .is_some_and(|ext| ext == "img")
        }));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn removes_expired_folder_artwork() {
        let (cache, dir) = temp_cache();
        let url =
            Url::parse("http://server:8080/api/v1/library/artwork?side=local&path=poster.jpg")
                .unwrap();
        cache.write(&url, b"old image");
        let path = cache.path(&url).unwrap();
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(600))
            .unwrap();
        assert!(cache.read(&url).is_none());
        assert!(!path.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_disabled_cache_never_touches_disk() {
        let cache = ImageCache::disabled();
        let url = Url::parse("http://server:8080/api/v1/library/poster?imdb=tt0000001&art=poster")
            .unwrap();
        assert!(cache.dir().is_none());
        cache.write(&url, b"ignored");
        assert!(cache.read(&url).is_none());
    }
}
