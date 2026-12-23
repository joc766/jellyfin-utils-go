#![forbid(unsafe_code)]

mod icons;
mod image_cache;
mod library;
mod player;
mod posters;
mod project;
mod state;
mod view;

use rune::{App, AppSpec};
use state::State;

fn main() {
    App::new(AppSpec {
        min_size: Some((830.0, 470.0)),
        setup: Some(State::setup),
        poll: Some(State::poll),
        scenes: &[
            ("library", |state| state.fixture(false)),
            ("project", State::fixture_project),
            ("file-info", |state| {
                state.fixture_project();
                let first = state
                    .detail
                    .value
                    .as_ref()
                    .and_then(|detail| detail.files.first());
                let remote = first.and_then(|file| file.remote.clone());
                let local = first.and_then(|file| file.local.clone());
                if let Some(remote) = remote {
                    state.inspect(
                        "Main feature · CRF 18".into(),
                        media_client::Side::Remote,
                        remote,
                    );
                }
                if let Some(mut local) = local {
                    local.vmaf = vec![media_client::Quality {
                        score: 96.4,
                        full: true,
                        width: 1920,
                        height: 1080,
                        ..Default::default()
                    }];
                    state.inspect(
                        "Main feature · CRF 18".into(),
                        media_client::Side::Local,
                        local,
                    );
                }
                for info in &mut state.inspections {
                    let mut details = fixture_details();
                    details.revision = info.copy.revision.clone();
                    info.details.value = Some(details);
                }
            }),
            ("project-progress", |state| {
                state.fixture_project();
                if let Some(job) = state
                    .jobs
                    .value
                    .as_mut()
                    .and_then(|page| page.jobs.first_mut())
                {
                    job.label = "VMAF · sample".into();
                    if let Some(media) = job.media.as_mut() {
                        media.kind = Some("vmaf".into());
                    }
                }
            }),
            ("queue", |state| state.fixture(true)),
        ],
        ..AppSpec::new("Media Manager", (1280.0, 800.0), State::new, view::app)
    })
    .on_power(|state, event, _| {
        if matches!(event, rune::PowerEvent::DidWake { user: true }) {
            state.refresh_jobs_on_wake();
        }
    })
    .run();
}

fn fixture_details() -> media_client::FileInfo {
    use media_client::{FileInfo, Format, Probe, Stream, StreamTags};
    FileInfo {
        revision: String::new(),
        probe_error: None,
        encoding: Some([("CRF", 18), ("Height", 1080)].into_iter().collect()),
        probe: Some(Probe {
            format: Some(Format {
                format_name: Some("mov,mp4,m4a,3gp,3g2,mj2".into()),
                duration: Some("4800".into()),
                bit_rate: Some("11780000".into()),
            }),
            streams: vec![
                Stream {
                    index: 0,
                    codec_type: "video".into(),
                    codec_name: Some("h264".into()),
                    width: Some(1920),
                    height: Some(1080),
                    channels: None,
                    channel_layout: None,
                    bit_rate: Some("10000000".into()),
                    sample_rate: None,
                    tags: None,
                },
                Stream {
                    index: 1,
                    codec_type: "audio".into(),
                    codec_name: Some("aac".into()),
                    width: None,
                    height: None,
                    channels: Some(2),
                    channel_layout: Some("stereo".into()),
                    bit_rate: Some("256700".into()),
                    sample_rate: Some("48000".into()),
                    tags: Some(StreamTags {
                        language: Some("eng".into()),
                        title: None,
                    }),
                },
                Stream {
                    index: 2,
                    codec_type: "audio".into(),
                    codec_name: Some("dts".into()),
                    width: None,
                    height: None,
                    channels: Some(6),
                    channel_layout: Some("5.1(side)".into()),
                    bit_rate: Some("1540000".into()),
                    sample_rate: Some("48000".into()),
                    tags: Some(StreamTags {
                        language: Some("eng".into()),
                        title: None,
                    }),
                },
            ],
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use media_client::{Kind, Side, Tree};
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    fn demo(queue: bool) -> Runtime<State> {
        let mut state = State::new();
        state.fixture(queue);
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut app = Runtime::new(state, view::app, (960.0, 600.0), env);
        app.frame(0.0);
        app
    }

    fn click(app: &mut Runtime<State>, key: &str) {
        let (x, y) = app
            .find(key)
            .unwrap_or_else(|| panic!("{key} is not visible"));
        app.pointer_down(x, y);
        app.pointer_up(x, y);
        app.frame(1.0 / 60.0);
    }

    #[test]
    fn transfer_arrows_follow_the_comparison_and_open_a_review() {
        let mut state = State::new();
        state.fixture_project();
        // Enable controls without setting up an HTTP client.
        state.offline = false;
        state.jobs.value.as_mut().unwrap().jobs.clear();
        let file = &mut state.detail.value.as_mut().unwrap().files[0];
        let remote = file.remote.take().unwrap();
        let mut app = Runtime::new(state, view::app, (960.0, 700.0), Env::new(true, 1.0));
        app.frame(0.0);
        let arrow = "transfer-compressed/example";
        let label = |app: &Runtime<State>| {
            app.elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some(arrow))
                .and_then(|element| element.label)
        };
        assert_eq!(label(&app).as_deref(), Some("Upload to Jellyfin"));
        click(&mut app, arrow);
        assert!(app.find("upload-name").is_some());
        app.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        app.frame(1.0 / 60.0);
        assert!(app.find("upload-name").is_none());

        let mut state = State::new();
        state.fixture_project();
        state.offline = false;
        state.jobs.value.as_mut().unwrap().jobs.clear();
        let file = &mut state.detail.value.as_mut().unwrap().files[0];
        file.local = None;
        file.remote = Some(remote);
        let mut app = Runtime::new(state, view::app, (960.0, 700.0), Env::new(true, 1.0));
        app.frame(0.0);
        assert_eq!(label(&app).as_deref(), Some("Download from Jellyfin"));
        click(&mut app, arrow);
        assert!(app.find("submit-action").is_some());
    }

    #[test]
    fn a_newer_local_copy_requires_explicit_replacement_review() {
        let mut state = State::new();
        state.fixture_project();
        state.offline = false;
        state.jobs.value.as_mut().unwrap().jobs.clear();
        let file = &mut state.detail.value.as_mut().unwrap().files[0];
        file.local.as_mut().unwrap().modified = 2000;
        let remote = file.remote.as_mut().unwrap();
        remote.name = remote.path.rsplit('/').next().unwrap().to_owned();
        remote.modified = 1000;
        file.check = Some(media_client::CopyCheck {
            verified: false,
            checking: false,
        });
        let mut app = Runtime::new(state, view::app, (960.0, 700.0), Env::new(true, 1.0));
        app.frame(0.0);
        click(&mut app, "transfer-compressed/example");
        let disabled = |app: &Runtime<State>| {
            app.elements()
                .into_iter()
                .find(|node| node.key.as_deref() == Some("submit-action"))
                .unwrap()
                .disabled
        };
        assert!(disabled(&app));
        click(&mut app, "replace-remote");
        assert!(!disabled(&app));
    }

    #[test]
    fn escape_discards_the_inline_version_tag_draft() {
        let mut state = State::new();
        state.fixture_project();
        state.offline = false;
        let mut app = Runtime::new(state, view::app, (1000.0, 760.0), Env::new(true, 1.0));
        app.enable_key_warnings();
        app.frame(0.0);
        click(&mut app, "info-local");
        app.settle_all();
        app.frame(0.0);
        let inspection = app.state.active_inspection().unwrap();
        use state::InspectorSection::{Compression, Sample, Streams, Summary, Vmaf};
        assert!(inspection.section_open(Summary));
        for section in [Sample, Vmaf, Streams, Compression] {
            assert!(!inspection.section_open(section));
        }
        click(&mut app, "edit-version");
        app.state.inspections[0].details.value = Some(fixture_details());
        app.invalidate();
        app.frame(1.0 / 60.0);
        assert!(app.find("property-Resolution").is_some());
        assert!(
            app.key_warnings().unwrap().is_empty(),
            "{:?}",
            app.key_warnings()
        );
        assert!(
            app.elements().iter().any(|element| {
                element.key.as_deref() == Some("version-tag") && element.focused
            })
        );
        app.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        app.frame(1.0 / 60.0);
        assert!(app.state.actions.edit.is_none());
        assert!(app.state.active_inspection().is_some());
        assert!(
            app.key_warnings().unwrap().is_empty(),
            "{:?}",
            app.key_warnings()
        );
    }

    #[test]
    fn history_cards_show_timing_without_progress_and_filters_apply_on_confirmation() {
        let mut state = State::new();
        state.fixture(true);
        state.history_open = true;
        let mut job = state.jobs.value.as_ref().unwrap().jobs[0].clone();
        job.status = "completed".into();
        job.finished = true;
        job.percent = 100.0;
        job.queued_at = Some(1_797_970_000_000);
        job.ended_at = Some(1_797_974_000_000);
        state.history.value = Some(media_client::JobPage {
            jobs: vec![job],
            next_before_id: None,
        });
        let mut app = Runtime::new(state, view::app, (960.0, 700.0), Env::new(true, 1.0));
        app.frame(0.0);
        assert!(app.find("job-217").is_some());
        assert!(app.find("history-outcome-failed").is_none());
        assert!(
            app.elements()
                .iter()
                .any(|node| node.text.as_deref().is_some_and(|text| {
                    text.contains("#217 · Completed")
                        && text.contains("Duration")
                        && text.contains("Finished")
                }))
        );
        assert!(
            !app.elements()
                .iter()
                .any(|node| matches!(node.text.as_deref(), Some("100.0%" | "Est. remaining")))
        );
        click(&mut app, "history-filters");
        click(&mut app, "history-outcome-failed");
        assert_eq!(app.state.history_filters.outcome, "");
        click(&mut app, "history-filters-apply");
        assert_eq!(app.state.history_filters.outcome, "failed");
        assert!(app.find("job-217").is_none());
    }

    #[test]
    fn bottom_bar_opens_the_queue_for_a_running_job() {
        let mut app = demo(false);
        assert!(app.find("current-job-bar").is_some());
        click(&mut app, "current-job-bar");
        assert!(app.state.queue_open);
        assert!(app.find("current-job-bar").is_none());
    }

    #[test]
    fn library_and_queue_switch_through_the_toolbar() {
        let mut app = demo(false);
        for (key, queue_open) in [("queue", true), ("library", false)] {
            click(&mut app, key);
            assert_eq!(app.state.queue_open, queue_open);
        }
        assert!(app.state.project.is_none());
    }

    #[test]
    fn both_shelves_are_visible_and_project_version_is_independent() {
        let mut app = demo(false);
        assert!(app.find("title-Local drive-Example Movie (1976)").is_some());
        assert!(app.find("title-Jellyfin-Example Movie (1976)").is_some());
        assert!(app.find("raw").is_none());
        assert!(app.find("compressed").is_none());
        click(&mut app, "title-Jellyfin-Example Movie (1976)");
        let project = app.state.project.as_ref().unwrap();
        assert_eq!(project.side, Side::Remote);
        assert_eq!(project.tree, Tree::Compressed);
        click(&mut app, "raw");
        assert_eq!(app.state.project.as_ref().unwrap().tree, Tree::Raw);
        click(&mut app, "compressed");
        assert_eq!(app.state.project.as_ref().unwrap().tree, Tree::Compressed);
        click(&mut app, "back-library");
        assert!(app.state.project.is_none());
        assert!(app.find("raw").is_none());
        click(&mut app, "tv");
        assert_eq!(app.state.kind, Kind::Tv);
        assert!(app.find("title-Local drive-Example Movie (1976)").is_none());
        click(&mut app, "movies");
        assert_eq!(app.state.kind, Kind::Movie);
        assert!(app.find("title-Local drive-Example Movie (1976)").is_some());
    }

    #[test]
    fn library_marks_running_transfer_on_the_local_card() {
        let mut state = State::new();
        state.fixture(false);
        let job = &mut state.jobs.value.as_mut().unwrap().jobs[0];
        job.status = "running".into();
        job.media.as_mut().unwrap().kind = Some("transfer".into());
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut app = Runtime::new(state, view::app, (960.0, 600.0), env);
        app.frame(0.0);
        assert!(
            app.find("title-job-Local drive-Example Movie (1976)")
                .is_some()
        );
        assert!(
            app.find("title-job-Jellyfin-Example Movie (1976)")
                .is_none()
        );
    }

    #[test]
    fn library_badges_queued_downloads_on_the_remote_card() {
        let mut state = State::new();
        state.fixture(false);
        let job = &mut state.jobs.value.as_mut().unwrap().jobs[0];
        job.status = "queued".into();
        job.media.as_mut().unwrap().kind = Some("download".into());
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut app = Runtime::new(state, view::app, (960.0, 600.0), env);
        app.frame(0.0);
        assert!(
            app.find("title-job-Local drive-Example Movie (1976)")
                .is_none()
        );
        let badge = app
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("title-job-Jellyfin-Example Movie (1976)"))
            .expect("queued badge on remote card");
        assert_eq!(badge.label.as_deref(), Some("Queued"));
        assert!(
            app.elements()
                .into_iter()
                .any(|e| e.text.as_deref() == Some("Queued"))
        );
    }

    #[test]
    fn file_info_opens_for_a_specific_copy_and_closes_to_the_project() {
        let mut state = State::new();
        state.fixture_project();
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut app = Runtime::new(state, view::app, (1000.0, 760.0), env);
        app.frame(0.0);
        let path = "compressed/movie/Example Movie/Example Movie - CRF 18.mp4";
        click(&mut app, "info-local");
        let info = app.state.active_inspection().unwrap();
        assert_eq!(info.side, Side::Local);
        assert_eq!(info.copy.revision, "demo");
        click(&mut app, "info-remote");
        assert_eq!(app.state.inspections.len(), 2);
        assert_eq!(app.state.active_inspection().unwrap().side, Side::Remote);
        app.settle_all();
        app.frame(0.0);
        click(&mut app, &format!("inspect-tab-Local-{path}"));
        assert_eq!(app.state.active_inspection().unwrap().side, Side::Local);
        assert!(app.find("close-file-info").is_none());
        click(&mut app, &format!("inspect-close-Local-{path}"));
        assert_eq!(app.state.inspections.len(), 1);
        assert_eq!(app.state.active_inspection().unwrap().side, Side::Remote);
        assert!(app.state.project.is_some());
        click(&mut app, &format!("inspect-close-Jellyfin-{path}"));
        assert!(app.state.inspections.is_empty());
        assert!(app.state.active_inspection().is_none());
        click(&mut app, "info-local");
        assert_eq!(app.state.inspections.len(), 1);
        click(&mut app, "back-library");
        assert!(app.state.inspections.is_empty());
        assert!(app.state.project.is_none());
    }

    #[test]
    fn file_info_pushes_the_workspace_without_fading() {
        fn element(app: &Runtime<State>, key: &str) -> rune::ElementInfo {
            app.elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some(key) && !element.exiting)
                .unwrap_or_else(|| panic!("{key} not mounted"))
        }

        let mut state = State::new();
        state.fixture_project();
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut app = Runtime::new(state, view::app, (1000.0, 760.0), env);
        app.frame(0.0);
        let closed = element(&app, "project-main");
        let toolbar = element(&app, "library").rect;

        click(&mut app, "info-local");
        app.frame(0.07);
        let opening = element(&app, "project-main");
        let panel = element(&app, "file-info");
        assert!(opening.rect[2] < closed.rect[2]);
        assert_eq!(opening.path, closed.path);
        assert_eq!(opening.opacity, 1.0);
        assert_eq!(panel.opacity, 1.0);
        assert_eq!(panel.rect[2], 370.0);
        assert_eq!(element(&app, "library").rect, toolbar);

        app.settle_all();
        app.frame(0.0);
        let opened = element(&app, "project-main");
        assert!(opened.rect[2] < opening.rect[2]);
        assert!((closed.rect[2] - opened.rect[2] - 384.0).abs() < 0.5);
        assert!(element(&app, "file-info").rect[0] < panel.rect[0]);

        click(&mut app, "info-remote");
        assert_eq!(element(&app, "project-main").rect, opened.rect);
        assert_eq!(element(&app, "file-info").opacity, 1.0);
        let path = "compressed/movie/Example Movie/Example Movie - CRF 18.mp4";
        click(&mut app, &format!("inspect-close-Jellyfin-{path}"));
        assert_eq!(element(&app, "project-main").rect, opened.rect);

        click(&mut app, &format!("inspect-close-Local-{path}"));
        app.frame(0.04);
        let closing = element(&app, "project-main");
        assert!(closing.rect[2] > opened.rect[2] && closing.rect[2] < closed.rect[2]);
        let panel = element(&app, "file-info");
        assert!(panel.inert);
        assert_eq!(panel.opacity, 1.0);

        for _ in 0..24 {
            app.frame(1.0 / 60.0);
        }
        assert!((element(&app, "project-main").rect[2] - closed.rect[2]).abs() < 0.5);
        assert!(app.state.closing_inspection.is_none());
        assert!(app.find("file-info").is_none());
    }

    #[test]
    fn copy_card_opens_info_but_its_job_button_does_not() {
        let mut state = State::new();
        state.fixture_project();
        if let Some(job) = state
            .jobs
            .value
            .as_mut()
            .and_then(|page| page.jobs.first_mut())
        {
            job.can_pause = true;
            if let Some(media) = job.media.as_mut() {
                media.kind = Some("vmaf".into());
            }
        }
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut app = Runtime::new(state, view::app, (1000.0, 760.0), env);
        app.frame(0.0);
        click(&mut app, "job-action-217");
        assert!(app.state.inspections.is_empty());
        click(&mut app, "info-local");
        assert_eq!(
            app.state.active_inspection().map(|info| info.side),
            Some(Side::Local)
        );
    }

    #[test]
    fn queued_badge_opens_the_queue_without_opening_file_info() {
        let mut state = State::new();
        state.fixture_project();
        if let Some(page) = state.jobs.value.as_mut() {
            let mut running = page.jobs[0].clone();
            running.can_pause = true;
            if let Some(media) = running.media.as_mut() {
                media.kind = Some("vmaf".into());
            }
            let mut queued = running.clone();
            queued.id = 218;
            queued.status = "queued".into();
            queued.percent = 0.0;
            queued.label = "VMAF · queued".into();
            page.jobs[0] = running;
            page.jobs.push(queued);
        }
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut app = Runtime::new(state, view::app, (1000.0, 760.0), env);
        app.frame(0.0);
        click(&mut app, "queued-Local drive-compressed/example");
        assert!(app.state.queue_open);
        assert!(app.state.inspections.is_empty());
    }

    #[test]
    fn queue_title_opens_its_project() {
        let mut app = demo(true);
        let (x, y) = app.find("job-title-217").unwrap();
        app.pointer_move(x, y);
        assert_eq!(app.cursor(), rune::Cursor::Pointer);
        click(&mut app, "job-title-217");
        assert!(!app.state.queue_open);
        let project = app
            .state
            .project
            .as_ref()
            .expect("project opened from queue");
        assert_eq!(project.title.folder, "Example Movie (1976)");
    }

    #[test]
    fn cancel_confirmation_keeps_the_card_in_place_and_escape_dismisses_it() {
        let mut app = demo(true);
        let card_rect = |app: &Runtime<State>| {
            app.elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some("job-217"))
                .unwrap()
                .rect
        };
        let original = card_rect(&app);
        click(&mut app, "cancel-217");
        assert_eq!(app.state.confirm_cancel, Some(217));
        assert!(!app.state.queue_busy);
        assert_eq!(card_rect(&app), original);
        assert!(app.find("confirm-cancel").is_some());

        app.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        app.frame(1.0 / 60.0);
        assert!(app.state.confirm_cancel.is_none());
        assert_eq!(card_rect(&app), original);

        click(&mut app, "cancel-217");
        click(&mut app, "keep-job");
        assert!(app.state.confirm_cancel.is_none());
    }
}
