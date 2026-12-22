use std::collections::HashMap;

use media_client::{Client, Side, Title};
use rune::{ImageLimits, Pixels, raster_rgba_contain};
use tokio::task::{JoinHandle, JoinSet};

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
        runtime: &tokio::runtime::Runtime,
        client: Client,
        side: Side,
        titles: &[Title],
        publish: impl Fn(u64, String, Option<Pixels>) + Send + 'static,
    ) {
        if self
            .request
            .as_ref()
            .is_some_and(|task| !task.is_finished())
        {
            return;
        }
        self.images
            .retain(|folder, _| titles.iter().any(|title| &title.folder == folder));
        let mut waiting = titles
            .iter()
            .filter(|t| !t.artwork_only && !self.images.contains_key(&t.folder))
            .filter_map(|title| {
                let urls = client.poster_urls(title, side);
                (!urls.is_empty()).then(|| (title.folder.clone(), urls))
            })
            .collect::<Vec<_>>()
            .into_iter();
        let generation = self.generation;
        self.request = Some(runtime.spawn(async move {
            let mut downloads = JoinSet::new();
            loop {
                while downloads.len() < CONCURRENT_DOWNLOADS {
                    let Some((folder, urls)) = waiting.next() else {
                        break;
                    };
                    let client = client.clone();
                    downloads.spawn(async move {
                        for url in urls {
                            let Ok(bytes) = client.poster_bytes(url).await else {
                                continue;
                            };
                            let pixels = tokio::task::spawn_blocking(move || {
                                let (w, h, rgba) =
                                    raster_rgba_contain(&bytes, 160, 240, ImageLimits::default())
                                        .ok()?;
                                Some(Pixels::from_rgba(w, h, rgba))
                            })
                            .await
                            .ok()
                            .flatten();
                            if pixels.is_some() {
                                return (folder, pixels);
                            }
                        }
                        (folder, None)
                    });
                }
                match downloads.join_next().await {
                    Some(Ok((folder, pixels))) => publish(generation, folder, pixels),
                    Some(Err(_)) => continue,
                    None => break,
                }
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use media_client::Kind;

    use super::*;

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
