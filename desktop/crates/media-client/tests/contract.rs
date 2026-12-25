use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::time::{Duration, SystemTime};

use media_client::{Client, FileCopy, Inventory, JobAction, Kind, ReadError, Side, Tree};
use reqwest::header::{CONTENT_RANGE, RANGE};
use serde_json::{Value, json};

#[test]
fn media_url_preserves_server_path_and_revision() {
    let client = Client::new("http://127.0.0.1:8080/api/v1/").unwrap();
    let file = FileCopy {
        path: "compressed/movie/Mémoire #1 & 2/Film + cut.mp4".into(),
        revision: "20:100:3".into(),
        bytes: 20,
        ..FileCopy::default()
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

#[test]
fn job_posts_fall_back_to_the_cached_title_poster() {
    let client = Client::new("http://server:8080").unwrap();
    let title = media_client::Title {
        folder: "A Film (2020) [imdbid-tt1234567]".into(),
        ..Default::default()
    };
    let urls = client.job_poster_urls(&title, None, &title.folder);
    assert_eq!(urls.len(), 1);
    assert_eq!(urls[0].path(), "/api/v1/library/poster");
    assert!(urls[0].query().unwrap().contains("imdb=tt1234567"));
}

#[tokio::test]
async fn library_reads_report_retry_delay_and_distinguish_invalid_responses() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = Client::new(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let server = std::thread::spawn(move || {
        let date = httpdate::fmt_http_date(SystemTime::now() + Duration::from_secs(120));
        for (status, headers, body) in [
            (
                "503 Service Unavailable",
                format!("Retry-After: {date}\r\n"),
                "Storage starting",
            ),
            ("200 OK", String::new(), "{broken"),
            ("200 OK", String::new(), "[]"),
        ] {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = BufReader::new(stream);
            let mut headers_read = String::new();
            while !headers_read.ends_with("\r\n\r\n") {
                assert_ne!(request.read_line(&mut headers_read).unwrap(), 0);
            }
            assert!(headers_read.starts_with("GET /api/v1/library/titles?kind=movie&side=remote "));
            assert!(
                headers_read
                    .to_ascii_lowercase()
                    .contains("\r\nx-request-id: ")
            );
            write!(request.get_mut(), "HTTP/1.1 {status}\r\n{headers}Connection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    let unavailable = client
        .read_titles(Kind::Movie, Side::Remote, 0)
        .await
        .unwrap_err();
    assert!(matches!(unavailable, ReadError::Http { status: 503, .. }));
    assert!(unavailable.retry_after().unwrap() >= Duration::from_secs(115));
    let invalid = client
        .read_titles(Kind::Movie, Side::Remote, 1)
        .await
        .unwrap_err();
    assert!(matches!(invalid, ReadError::Decode(_)));
    assert!(invalid.retry_after().is_none());
    assert!(
        client
            .read_titles(Kind::Movie, Side::Remote, 2)
            .await
            .unwrap()
            .is_empty()
    );
    server.join().unwrap();
}

#[tokio::test]
async fn desktop_submits_revision_pinned_actions_to_v1() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = Client::new(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let folder = "Film (2020) [imdbid-tt1234567]";
    let copy = |tree, name: &str, revision: &str| FileCopy {
        path: format!("{tree}/movie/{folder}/{name}"),
        name: name.into(),
        revision: revision.into(),
        ..FileCopy::default()
    };
    let local = copy("compressed", "Film - Extended.mkv", "local-rev");
    let remote = copy("compressed", "Film - Jellyfin.mkv", "remote-rev");
    let raw = copy("raw", "Film.mkv", "raw-rev");
    let inventory = Inventory {
        checking_copies: false,
        tree: Tree::Compressed,
        local_folder: folder.into(),
        remote_folder: folder.into(),
        local_present: true,
        remote_present: true,
        cleanup: None,
        local_error: None,
        remote_error: None,
        fingerprint: Some("reviewed".into()),
    };
    let expected = [
        (
            "POST /api/v1/library/version-tag HTTP/1.1",
            json!({
                "path": local.path, "revision": "local-rev", "tag": "Extended"
            }),
            "200 OK",
            json!({"path": local.path}),
        ),
        (
            "POST /api/v1/movies/transfer HTTP/1.1",
            json!({
                "folder": folder, "remoteFolder": folder, "tree": "compressed", "library": "movie",
                "fingerprint": "reviewed", "files": [{
                    "name": "Film - Extended.mkv", "destinationName": "Film - Jellyfin.mkv", "replaceRevision": "remote-rev"
                }]
            }),
            "202 Accepted",
            json!({"jobIds": [71]}),
        ),
        (
            "POST /api/v1/remote/download HTTP/1.1",
            json!({
                "path": remote.path, "revision": "remote-rev", "localPath": remote.path
            }),
            "202 Accepted",
            json!({"jobIds": [72]}),
        ),
        (
            "POST /api/v1/vmaf HTTP/1.1",
            json!({
                "raw": raw.path, "rawRevision": "raw-rev", "output": local.path, "outputRevision": "local-rev", "full": false
            }),
            "202 Accepted",
            json!({"jobIds": [73]}),
        ),
        (
            "POST /api/v1/library/poster-upload HTTP/1.1",
            json!({
                "kind": "movie", "folder": folder, "art": "poster", "fingerprint": "art-review", "replace": true
            }),
            "202 Accepted",
            json!({"jobIds": [74]}),
        ),
    ];
    let server = std::thread::spawn(move || {
        for (request_line, request_body, status, response) in expected {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim_end(), request_line);
            let mut length = None;
            loop {
                line.clear();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                let header = line.trim_end();
                if header.is_empty() {
                    break;
                }
                if let Some(value) = header.strip_prefix("content-length:") {
                    length = Some(value.trim().parse::<usize>().unwrap());
                }
            }
            let mut payload = vec![0; length.unwrap()];
            reader.read_exact(&mut payload).unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&payload).unwrap(),
                request_body
            );
            let response = response.to_string();
            write!(socket, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
        }
    });
    assert_eq!(
        client.edit_version(&local, "Extended").await.unwrap().path,
        local.path
    );
    assert_eq!(
        client
            .upload(Kind::Movie, &inventory, &local, &remote.name, Some(&remote))
            .await
            .unwrap()
            .job_ids,
        [71]
    );
    assert_eq!(
        client
            .download(&remote, &remote.path)
            .await
            .unwrap()
            .job_ids,
        [72]
    );
    assert_eq!(
        client.test_vmaf(&raw, &local, false).await.unwrap().job_ids,
        [73]
    );
    let artwork = media_client::ArtworkUpload {
        destination: "compressed/movie/Film/poster.jpg".into(),
        fingerprint: "art-review".into(),
        replace: true,
        uploaded: false,
    };
    assert_eq!(
        client
            .upload_artwork(Kind::Movie, folder, "poster", &artwork)
            .await
            .unwrap()
            .job_ids,
        [74]
    );
    server.join().unwrap();
}

#[tokio::test]
async fn desktop_permanently_deletes_a_revision_pinned_library_file() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = Client::new(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let copy = FileCopy {
        path: "compressed/movie/Film (2020)/Film - Jellyfin.mkv".into(),
        revision: "remote:42:9".into(),
        ..FileCopy::default()
    };
    let expected_copy = copy.clone();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(line.trim_end(), "DELETE /api/v1/library/file HTTP/1.1");
        let mut length = None;
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            let header = line.trim_end();
            if header.is_empty() {
                break;
            }
            if let Some(value) = header.strip_prefix("content-length:") {
                length = Some(value.trim().parse::<usize>().unwrap());
            }
        }
        let mut payload = vec![0; length.unwrap()];
        reader.read_exact(&mut payload).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&payload).unwrap(),
            json!({
                "side": "remote", "path": expected_copy.path,
                "revision": "remote:42:9", "permanent": true
            })
        );
        write!(
            socket,
            "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
    });
    client.delete_file(Side::Remote, &copy).await.unwrap();
    server.join().unwrap();
}

#[test]
fn cleanup_metadata_deserializes_for_titles_and_inventories() {
    let title: media_client::Title = serde_json::from_str(
        r#"{
            "Folder":"Film (2020)",
            "Raw":true,
            "Compressed":false,
            "RawFolder":"Film (2020)",
            "RawCleanup":{"status":"empty","ignoredFiles":[".DS_Store","nested/.DS_Store"]}
        }"#,
    )
    .unwrap();
    let cleanup = title.raw_cleanup.unwrap();
    assert_eq!(cleanup.status, media_client::CleanupStatus::Empty);
    assert_eq!(cleanup.ignored_files, [".DS_Store", "nested/.DS_Store"]);

    let detail: media_client::Detail = serde_json::from_str(
        r#"{
            "inventories":[{
                "tree":"compressed","localFolder":"Film (2020)","remoteFolder":"Film (2020)",
                "localPresent":true,"remotePresent":false,
                "cleanup":{"status":"busy"}
            }],
            "files":[]
        }"#,
    )
    .unwrap();
    let inventory = &detail.inventories[0];
    assert!(inventory.local_present);
    assert!(!inventory.remote_present);
    assert_eq!(
        inventory.cleanup.as_ref().unwrap().status,
        media_client::CleanupStatus::Busy
    );
}

#[tokio::test]
async fn desktop_removes_only_the_requested_empty_local_folders() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = Client::new(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(
            line.trim_end(),
            "POST /api/v1/library/remove-empty HTTP/1.1"
        );
        let mut length = None;
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            let header = line.trim_end();
            if header.is_empty() {
                break;
            }
            if let Some(value) = header.strip_prefix("content-length:") {
                length = Some(value.trim().parse::<usize>().unwrap());
            }
        }
        let mut payload = vec![0; length.unwrap()];
        reader.read_exact(&mut payload).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&payload).unwrap(),
            json!({
                "kind": "tv", "folder": "Example Show (2020)",
                "trees": ["raw"]
            })
        );
        write!(
            socket,
            "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
    });
    client
        .remove_empty_folders(Kind::Tv, "Example Show (2020)", &[Tree::Raw])
        .await
        .unwrap();
    server.join().unwrap();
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
    let _ = client.local_only(Kind::Movie).await.unwrap();
    let catalog = client.movies().await.unwrap();
    assert!(catalog.movies.is_some());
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
        let inspection = client.file_info(side, file, false).await.unwrap();
        let probe = inspection.probe.expect("ffprobe result");
        assert!(
            probe
                .streams
                .iter()
                .any(|stream| stream.codec_type == "video")
        );
        let mut stale = file.clone();
        stale.revision.push_str("-stale");
        assert!(
            client
                .file_info(side, &stale, false)
                .await
                .unwrap_err()
                .contains("File changed")
        );
        let codecs: Vec<_> = probe
            .streams
            .iter()
            .map(|stream| {
                (
                    stream.codec_type.as_str(),
                    stream.codec_name.as_deref().unwrap_or("?"),
                )
            })
            .collect();
        println!("Verified {side}: {} · {codecs:?}", title.folder);
    }
}

#[tokio::test]
#[ignore = "mutates only a disposable server queue with seeded test jobs"]
async fn isolated_queue_controls() {
    let url = std::env::var("MEDIA_MANAGER_QUEUE_FIXTURE_URL").unwrap();
    assert!(url.starts_with("http://127.0.0.1:"));
    let client = Client::new(&url).unwrap();
    let page = client.jobs().await.unwrap();
    assert_eq!(page.jobs.len(), 3);
    assert_eq!(page.jobs[0].label, "Rune fixture: blocker");
    let first = &page.jobs[1];
    let second = &page.jobs[2];
    assert_eq!(first.label, "Rune fixture: transfer");
    assert_eq!(second.label, "Rune fixture: waiting");

    let order = JobAction::Reorder {
        before: vec![first.id, second.id],
        after: vec![second.id, first.id],
    };
    client.job_action(&order).await.unwrap();
    assert!(client.job_action(&order).await.unwrap_err().contains("409"));
    assert_eq!(client.jobs().await.unwrap().jobs[1].id, second.id);

    client
        .job_action(&JobAction::Pause(first.id))
        .await
        .unwrap();
    assert_eq!(client.jobs().await.unwrap().jobs[2].status, "paused");
    client
        .job_action(&JobAction::Resume(first.id))
        .await
        .unwrap();
    assert_eq!(client.jobs().await.unwrap().jobs[2].status, "queued");
    client
        .job_action(&JobAction::Cancel(first.id))
        .await
        .unwrap();
    let mut cancelled = false;
    tokio::time::timeout(
        Duration::from_secs(5),
        client.watch_job(first.id, |job| {
            cancelled = job.finished && job.status == "cancelled";
        }),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(cancelled);
}
