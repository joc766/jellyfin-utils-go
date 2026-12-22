use std::time::Duration;

use media_client::{Client, FileCopy, Kind, Side, Tree};
use reqwest::header::{CONTENT_RANGE, RANGE};

#[test]
fn media_url_preserves_server_path_and_revision() {
    let client = Client::new("http://127.0.0.1:8080/api/v1/").unwrap();
    let file = FileCopy {
        path: "compressed/movie/Mémoire #1 & 2/Film + cut.mp4".into(),
        revision: "20:100:3".into(),
        bytes: 20,
    };
    let url = client.media_url(Side::Remote, &file);
    assert_eq!(url.path(), "/api/v1/media/play");
    assert_eq!(
        url.query_pairs().collect::<Vec<_>>(),
        vec![
            ("side".into(), "remote".into()),
            ("path".into(), file.path.into()),
            ("revision".into(), file.revision.into())
        ]
    );
    assert!(Client::new("file:///tmp/test").is_err());
    assert!(Client::new("http://localhost/#library").is_err());
}

#[tokio::test]
#[ignore = "read-only integration check; set MEDIA_MANAGER_URL"]
async fn live_library_queue_and_ranges() {
    let client = Client::new(&std::env::var("MEDIA_MANAGER_URL").unwrap()).unwrap();
    let (local, remote, tv, jobs, history) = tokio::join!(
        client.titles(Kind::Movie, Side::Local),
        client.titles(Kind::Movie, Side::Remote),
        client.titles(Kind::Tv, Side::Remote),
        client.jobs(),
        client.history(None),
    );
    let _ = tv.unwrap();
    let history = history.unwrap();
    let jobs = jobs.unwrap();
    if let Some(job) = jobs.jobs.first().or_else(|| history.jobs.first()) {
        let id = job.id;
        let (send, mut receive) = tokio::sync::mpsc::unbounded_channel();
        let stream = tokio::spawn(async move {
            client
                .watch_job(id, |snapshot| {
                    let _ = send.send(snapshot);
                })
                .await
        });
        let snapshot = tokio::time::timeout(Duration::from_secs(8), receive.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(snapshot.id, id);
        stream.abort();
        let _ = stream.await;
    }
    let client = Client::new(&std::env::var("MEDIA_MANAGER_URL").unwrap()).unwrap();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    for (side, titles) in [
        (Side::Local, local.unwrap()),
        (Side::Remote, remote.unwrap()),
    ] {
        let Some(title) = titles.iter().find(|title| title.compressed) else {
            continue;
        };
        let detail = client.title(Kind::Movie, &title.folder).await.unwrap();
        let file = detail
            .files
            .iter()
            .filter(|file| file.tree == Tree::Compressed)
            .find_map(|file| {
                match side {
                    Side::Local => file.local.as_ref(),
                    Side::Remote => file.remote.as_ref(),
                }
                .filter(|copy| copy.is_video())
            })
            .expect("compressed video from the selected library");
        let url = client.media_url(side, file);
        let head = http
            .head(url.clone())
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        assert_eq!(head.headers()["content-length"], file.bytes.to_string());
        let offset = file.bytes / 2;
        let range = http
            .get(url)
            .header(RANGE, format!("bytes={offset}-{offset}"))
            .send()
            .await
            .unwrap();
        assert_eq!(range.status(), 206);
        assert_eq!(
            range.headers()[CONTENT_RANGE],
            format!("bytes {offset}-{offset}/{}", file.bytes)
        );
        assert_eq!(range.bytes().await.unwrap().len(), 1);
        println!("Verified {side}: {}", title.folder);
    }
}
