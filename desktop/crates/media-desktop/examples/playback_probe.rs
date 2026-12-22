#[path = "../src/player.rs"]
mod player;

use media_client::Side;
use rune::{AppSpec, Cx, El, SurfaceFit, Tx, Waker, col, el, text};
use std::time::{Duration, Instant};

struct Probe {
    preview: Option<player::Preview>,
    start: Instant,
    pause: Option<(Instant, f64)>,
    resumed: bool,
}

fn setup(probe: &mut Probe, waker: Waker) {
    probe.preview = Some(player::Preview::new(
        "Playback test".into(),
        Side::Local,
        std::env::var("MEDIA_MANAGER_TEST_VIDEO").unwrap(),
        25,
        waker,
    ));
}

fn poll(probe: &mut Probe, _: f64, tx: &mut Tx) -> bool {
    if probe.start.elapsed() > Duration::from_secs(55) {
        eprintln!("Playback timed out");
        std::process::exit(1);
    }
    let Some(preview) = &mut probe.preview else {
        return false;
    };
    preview.poll(tx);
    if !probe.resumed {
        let time = preview.player.time();
        if let Some((paused_at, pause_time)) = probe.pause {
            if paused_at.elapsed() >= Duration::from_secs(1) {
                assert!(
                    (time - pause_time).abs() < 0.5,
                    "Sample advanced while paused"
                );
                assert_eq!(preview.playback_action(), Some("Resume"));
                preview.toggle_pause();
                probe.resumed = true;
            }
        } else if let Some(duration) = preview.player.duration()
            && time > duration * 0.25 + 1.0
            && preview.playback_action() == Some("Pause")
        {
            preview.toggle_pause();
            probe.pause = Some((Instant::now(), time));
        }
        tx.wake_after(Duration::from_millis(50));
    }
    let status = preview.status();
    if status == "Sample ended" {
        let expected = preview.player.duration().unwrap() * 0.25 + 12.0;
        let actual = preview.player.time();
        let frame = preview.player.presented_time();
        eprintln!("Expected stop {expected:.3}s; actual {actual:.3}s; presented {frame:?}");
        let passed = probe.resumed
            && (expected - actual).abs() < 0.5
            && frame.is_some_and(|p| (expected - p).abs() < 0.5);
        std::process::exit(if passed { 0 } else { 1 });
    }
    if status.starts_with("Preview unavailable") {
        eprintln!("{status}");
        std::process::exit(1);
    }
    true
}

fn view(probe: &Probe, _: &mut Cx<Probe>) -> El {
    let Some(preview) = &probe.preview else {
        return text("Opening");
    };
    col()
        .child(text(format!("{} · {}", preview.title, preview.side)))
        .child(
            el().size(500.0, 280.0)
                .video(&preview.player, SurfaceFit::Fit),
        )
        .child(text(preview.status()))
}

fn main() {
    rune::run(AppSpec {
        setup: Some(setup),
        poll: Some(poll),
        ..AppSpec::new(
            "Media Manager playback probe",
            (500.0, 340.0),
            || Probe {
                preview: None,
                start: Instant::now(),
                pause: None,
                resumed: false,
            },
            view,
        )
    });
}
