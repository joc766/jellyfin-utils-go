use std::collections::HashMap;

use futures_util::{StreamExt, stream};
use media_client::{Client, Side, Title, Url};
use rune::Pixels;
#[cfg(not(target_arch = "wasm32"))]
use rune::{ImageLimits, raster_rgba_contain};

use crate::image_cache::ImageCache;
use crate::platform::{JoinHandle, Runtime, TaskBound};

const CONCURRENT_DOWNLOADS: usize = 4;

#[derive(Default)]
pub struct Posters {
    request: Option<JoinHandle<()>>,
    images: HashMap<String, Option<Pixels>>,
    generation: u64,
}

impl Posters {
    pub fn get(&self, folder: &str) -> Option<&Pixels> {
        self.images.get(folder).and_then(Option::as_ref)
    }

    pub fn reset(&mut self) {
        if let Some(request) = self.request.take() {
            request.abort();
        }
        self.generation += 1;
        self.images.clear();
    }

    pub fn accept(&mut self, generation: u64, folder: String, pixels: Option<Pixels>) {
        if generation == self.generation {
            self.images.insert(folder, pixels);
        }
    }

    pub fn load(
        &mut self,
        runtime: &Runtime,
        client: Client,
        side: Side,
        titles: &[Title],
        cache: ImageCache,
        publish: impl Fn(u64, String, Option<Pixels>) + TaskBound + 'static,
    ) {
        let entries = titles
            .iter()
            .filter(|title| !title.artwork_only)
            .map(|title| (title.folder.clone(), client.poster_urls(title, side)))
            .collect();
        self.load_entries(runtime, client, entries, cache, publish);
    }

    pub fn load_entries(
        &mut self,
        runtime: &Runtime,
        client: Client,
        entries: Vec<(String, Vec<Url>)>,
        cache: ImageCache,
        publish: impl Fn(u64, String, Option<Pixels>) + TaskBound + 'static,
    ) {
        if self
            .request
            .as_ref()
            .is_some_and(|task| !task.is_finished())
        {
            return;
        }
        self.images
            .retain(|folder, _| entries.iter().any(|(key, _)| key == folder));
        let waiting: Vec<_> = entries
            .into_iter()
            .filter(|(folder, urls)| !urls.is_empty() && !self.images.contains_key(folder))
            .collect();
        let generation = self.generation;
        self.request = Some(runtime.spawn(async move {
            let mut downloads = stream::iter(waiting.into_iter().map(move |(folder, urls)| {
                let client = client.clone();
                let cache = cache.clone();
                async move { (folder, load_image(&client, urls, (160, 240), &cache).await) }
            }))
            .buffer_unordered(CONCURRENT_DOWNLOADS);
            while let Some((folder, pixels)) = downloads.next().await {
                publish(generation, folder, pixels);
            }
        }));
    }
}

pub async fn load_image(
    client: &Client,
    urls: Vec<Url>,
    size: (u32, u32),
    cache: &ImageCache,
) -> Option<Pixels> {
    for url in urls {
        if let Some(pixels) = cache.decoded(&url, size) {
            return Some(pixels);
        }
        if let Some(bytes) = cache.read(&url) {
            if let Some(pixels) = decode(bytes, size).await {
                cache.store_decoded(&url, size, &pixels);
                return Some(pixels);
            }
            cache.remove(&url);
        }
        let flight = cache.flight(&url).await;
        let _guard = flight.lock().await;
        if let Some(pixels) = cache.decoded(&url, size) {
            return Some(pixels);
        }
        if let Some(bytes) = cache.read(&url) {
            if let Some(pixels) = decode(bytes, size).await {
                cache.store_decoded(&url, size, &pixels);
                return Some(pixels);
            }
            cache.remove(&url);
        }
        let Ok(bytes) = client.poster_bytes(url.clone()).await else {
            continue;
        };
        #[cfg(not(target_arch = "wasm32"))]
        let pixels = {
            let writer = cache.clone();
            let cache_url = url.clone();
            tokio::task::spawn_blocking(move || {
                let pixels = raster(&bytes, size)?;
                writer.write(&cache_url, &bytes);
                Some(pixels)
            })
            .await
            .ok()
            .flatten()
        };
        #[cfg(target_arch = "wasm32")]
        let pixels = decode(bytes, size).await;
        if let Some(pixels) = pixels {
            cache.store_decoded(&url, size, &pixels);
            return Some(pixels);
        }
    }
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn raster(bytes: &[u8], size: (u32, u32)) -> Option<Pixels> {
    let (w, h, rgba) = raster_rgba_contain(bytes, size.0, size.1, ImageLimits::default()).ok()?;
    Some(Pixels::from_rgba(w, h, rgba))
}

#[cfg(not(target_arch = "wasm32"))]
async fn decode(bytes: Vec<u8>, size: (u32, u32)) -> Option<Pixels> {
    tokio::task::spawn_blocking(move || raster(&bytes, size))
        .await
        .ok()
        .flatten()
}

#[cfg(target_arch = "wasm32")]
async fn decode(bytes: Vec<u8>, size: (u32, u32)) -> Option<Pixels> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{Blob, CanvasRenderingContext2d, HtmlCanvasElement, ImageBitmap};

    let window = web_sys::window()?;
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes.as_slice()));
    let blob = Blob::new_with_u8_array_sequence(&parts).ok()?;
    let bitmap: ImageBitmap = JsFuture::from(window.create_image_bitmap_with_blob(&blob).ok()?)
        .await
        .ok()?
        .dyn_into()
        .ok()?;
    let pixels = (|| {
        let canvas: HtmlCanvasElement = window
            .document()?
            .create_element("canvas")
            .ok()?
            .dyn_into()
            .ok()?;
        let scale = (size.0 as f64 / bitmap.width() as f64)
            .min(size.1 as f64 / bitmap.height() as f64)
            .min(1.0);
        let width = (bitmap.width() as f64 * scale).round().max(1.0) as u32;
        let height = (bitmap.height() as f64 * scale).round().max(1.0) as u32;
        canvas.set_width(width);
        canvas.set_height(height);
        let context: CanvasRenderingContext2d = canvas.get_context("2d").ok()??.dyn_into().ok()?;
        context
            .draw_image_with_image_bitmap_and_dw_and_dh(
                &bitmap,
                0.0,
                0.0,
                width as f64,
                height as f64,
            )
            .ok()?;
        let rgba = context
            .get_image_data(0.0, 0.0, width as f64, height as f64)
            .ok()?
            .data()
            .0;
        Some(Pixels::from_rgba(width, height, rgba))
    })();
    bitmap.close();
    pixels
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use media_client::Kind;

    use super::*;

    #[test]
    fn concurrent_and_repeated_loads_share_one_download() {
        let png = rune::encode_png_rgba8(1, 1, &[255, 0, 0, 255]).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            count.fetch_add(1, Ordering::Relaxed);
            let mut request = [0u8; 2048];
            let mut seen = String::new();
            while !seen.contains("\r\n\r\n") {
                let n = stream.read(&mut request).unwrap();
                if n == 0 {
                    break;
                }
                seen.push_str(&String::from_utf8_lossy(&request[..n]));
            }
            std::thread::sleep(Duration::from_millis(80));
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                png.len()
            )
            .unwrap();
            stream.write_all(&png).unwrap();
        });
        let client = Client::new(&format!("http://{addr}")).unwrap();
        let url = Url::parse(&format!(
            "http://{addr}/api/v1/library/artwork?side=local&path=poster.jpg"
        ))
        .unwrap();
        let cache_dir =
            std::env::temp_dir().join(format!("media-manager-poster-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache_dir);
        let cache = ImageCache::at(cache_dir.clone());
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (first, second) = runtime.block_on(async {
            tokio::join!(
                load_image(&client, vec![url.clone()], (32, 32), &cache),
                load_image(&client, vec![url.clone()], (32, 32), &cache),
            )
        });
        assert!(first.is_some() && second.is_some());
        assert!(
            runtime
                .block_on(load_image(&client, vec![url], (32, 32), &cache))
                .is_some()
        );
        assert_eq!(requests.load(Ordering::Relaxed), 1);
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(cache_dir);
    }

    #[test]
    #[ignore = "read-only integration check; set MEDIA_MANAGER_URL"]
    fn live_posters_decode_for_both_locations() {
        let client = Client::new(&std::env::var("MEDIA_MANAGER_URL").unwrap()).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        for side in [Side::Local, Side::Remote] {
            let titles = runtime.block_on(client.titles(Kind::Movie, side)).unwrap();
            let titles: Vec<_> = titles
                .into_iter()
                .filter(|t| !t.artwork_only && !client.poster_urls(t, side).is_empty())
                .take(CONCURRENT_DOWNLOADS)
                .collect();
            assert!(!titles.is_empty());
            let (send, receive) = mpsc::channel();
            let mut posters = Posters::default();
            posters.load(
                &runtime,
                client.clone(),
                side,
                &titles,
                ImageCache::disabled(),
                move |generation, folder, pixels| {
                    let _ = send.send((generation, folder, pixels));
                },
            );
            for _ in &titles {
                let (generation, folder, pixels) =
                    receive.recv_timeout(Duration::from_secs(20)).unwrap();
                posters.accept(generation, folder, pixels);
            }
            let decoded = titles
                .iter()
                .filter(|title| posters.get(&title.folder).is_some())
                .count();
            assert!(decoded > 0, "{side}: no posters could be decoded");
            println!(
                "{side}: decoded {decoded}/{} poster candidates",
                titles.len()
            );
        }
    }
}
