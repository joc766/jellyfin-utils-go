#![forbid(unsafe_code)]

mod icons;
mod image_cache;
mod library;
mod platform;
#[cfg(not(target_arch = "wasm32"))]
mod player;
mod posters;
mod project;
mod state;
mod view;

use rune::{App, AppSpec};
use state::State;

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen(start))]
pub fn start() {
    let app = App::new(AppSpec {
        min_size: Some((830.0, 470.0)),
        setup: Some(State::setup),
        poll: Some(State::poll),
        scenes: &[
            ("library", |state| state.fixture(false)),
            ("library-cleanup", fixture_library_cleanup),
            ("project", State::fixture_project),
            ("project-cleanup", fixture_cleanup),
            ("project-cleanup-dialog", |state| {
                fixture_cleanup(state);
                state.offline = false;
                state.begin_cleanup_project();
                state.toggle_cleanup_details();
            }),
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
    });
    #[cfg(target_os = "macos")]
    let app = app.titlebar(rune::Titlebar::new(view::TITLEBAR_HEIGHT).traffic_lights(10.0, 12.0));
    #[cfg(not(target_arch = "wasm32"))]
    let app = app
        .on_power(|state, event, _| {
            if matches!(event, rune::PowerEvent::DidWake { user: true }) {
                state.recover_connection();
            }
        })
        .on_window_event(|state, event, _| {
            matches!(event, rune::WindowEvent::Focused(true)) && state.recover_if_overdue()
        });
    #[cfg(target_arch = "wasm32")]
    let app = app.on_visibility(|state, visible, _| {
        if visible {
            state.recover_connection();
        }
    });
    app.run();
}

fn fixture_library_cleanup(state: &mut State) {
    state.fixture(false);
    state.jobs.value.as_mut().unwrap().jobs.clear();
    let title = &mut state.shelves[0].titles.value.as_mut().unwrap()[0];
    title.raw_folder = title.folder.clone();
    title.compressed_folder = title.folder.clone();
    title.raw_cleanup = Some(media_client::FolderCleanup {
        status: media_client::CleanupStatus::Empty,
        ignored_files: vec![".DS_Store".into()],
    });
    title.compressed_cleanup = Some(media_client::FolderCleanup {
        status: media_client::CleanupStatus::Empty,
        ignored_files: Vec::new(),
    });
}

fn fixture_cleanup(state: &mut State) {
    state.fixture_project();
    state.jobs.value.as_mut().unwrap().jobs.clear();
    let detail = state.detail.value.as_mut().unwrap();
    detail.files.clear();
    detail.inventories = vec![
        media_client::Inventory {
            tree: media_client::Tree::Raw,
            local_folder: "Example Movie (1976)".into(),
            remote_folder: "Example Movie (1976)".into(),
            local_present: true,
            remote_present: false,
            cleanup: Some(media_client::FolderCleanup {
                status: media_client::CleanupStatus::Empty,
                ignored_files: vec![".DS_Store".into()],
            }),
            local_error: None,
            remote_error: None,
            fingerprint: Some("raw-review".into()),
            checking_copies: false,
        },
        media_client::Inventory {
            tree: media_client::Tree::Compressed,
            local_folder: "Example Movie (1976)".into(),
            remote_folder: "Example Movie (1976)".into(),
            local_present: true,
            remote_present: true,
            cleanup: Some(media_client::FolderCleanup {
                status: media_client::CleanupStatus::Empty,
                ignored_files: Vec::new(),
            }),
            local_error: None,
            remote_error: None,
            fingerprint: Some("compressed-review".into()),
            checking_copies: false,
        },
    ];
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
    use media_client::{Kind, Side};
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

    fn cmd_key(app: &mut Runtime<State>, key: char) {
        app.key(KeyEvent {
            key: Key::Command(key),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        app.frame(1.0 / 60.0);
    }

    fn compact_app(queue: bool) -> Runtime<State> {
        let mut state = State::new();
        state.fixture(queue);
        Runtime::new(state, view::app, (390.0, 844.0), Env::new(true, 1.0))
    }

    fn element(app: &Runtime<State>, key: &str) -> rune::ElementInfo {
        app.elements()
            .into_iter()
            .find(|node| node.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not mounted"))
    }

    #[test]
    fn mobile_navigation_drawer_and_current_job_bar() {
        let mut app = compact_app(false);
        app.frame(0.0);
        assert!(app.find("navigation-sidebar").is_none());
        assert!(app.find("bottom-navigation").is_none());
        assert!(app.find("open-navigation").is_some());
        assert!(app.find("current-job-bar").is_some());
        let library_scroll = element(&app, "library-scroll").rect;
        let search = element(&app, "library-search").rect;
        assert!(
            search[1] >= library_scroll[1],
            "{search:?} {library_scroll:?}"
        );
        let header = element(&app, "mobile-header").rect;
        assert!(
            header[1] >= library_scroll[1],
            "{header:?} {library_scroll:?}"
        );
        let bar = element(&app, "current-job-bar").rect;
        assert!(
            bar[1] < library_scroll[1] + library_scroll[3],
            "job bar should overlay the scroll area: {bar:?} {library_scroll:?}"
        );
        assert!(
            bar[0] >= 0.0 && bar[0] + bar[2] <= 390.0,
            "job bar should fit the viewport: {bar:?}"
        );
        assert!(!app.state.navigation.is_open());

        click(&mut app, "open-navigation");
        app.settle_all();
        app.frame(0.0);
        assert!(app.state.navigation.is_open());
        assert!(app.find("server-connection").is_some());
        assert!(app.find("open-web").is_some());
        let open_web = element(&app, "open-web").rect;
        let queue = element(&app, "queue").rect;
        assert!(open_web[1] > queue[1] + 100.0, "{open_web:?} {queue:?}");

        click(&mut app, "queue");
        app.settle_all();
        app.frame(0.0);
        assert!(app.state.queue_open);
        assert!(!app.state.navigation.is_open());
        assert!(app.find("current-job-bar").is_none());
        let job_list = element(&app, "job-list").rect;
        let queue_view = element(&app, "queue-view").rect;
        assert!(queue_view[1] >= job_list[1], "{queue_view:?} {job_list:?}");

        click(&mut app, "open-navigation");
        app.settle_all();
        app.frame(0.0);
        click(&mut app, "library");
        app.settle_all();
        app.frame(0.0);
        assert!(!app.state.queue_open);
        assert!(!app.state.navigation.is_open());

        click(&mut app, "current-job-bar");
        app.frame(0.0);
        assert!(app.state.queue_open);
    }

    #[test]
    fn mobile_edge_swipe_opens_navigation_drawer() {
        let mut app = compact_app(false);
        app.frame(0.0);
        app.pointer_down(6.0, 300.0);
        app.frame(1.0 / 60.0);
        app.pointer_move(90.0, 300.0);
        app.frame(1.0 / 60.0);
        app.pointer_move(220.0, 300.0);
        app.frame(1.0 / 60.0);
        app.pointer_up(220.0, 300.0);
        app.settle_all();
        app.frame(0.0);
        assert!(app.state.navigation.is_open());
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
            app.elements()
                .iter()
                .any(|element| element.focused && element.path.contains("version-tag"))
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
    fn queue_switches_between_active_and_history_without_fading() {
        let mut app = demo(false);
        cmd_key(&mut app, '2');
        click(&mut app, "history");
        assert!(app.state.history_open);
        assert!(
            app.elements()
                .iter()
                .any(|node| node.key.as_deref() == Some("history-search") && node.opacity == 1.0)
        );
        click(&mut app, "active-jobs");
        assert!(!app.state.history_open);
        assert!(
            app.elements()
                .iter()
                .any(|node| node.key.as_deref() == Some("job-list") && node.opacity == 1.0)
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
        let nodes = app.elements();
        let bottom = |key: &str| {
            let rect = nodes
                .iter()
                .find(|node| node.key.as_deref() == Some(key))
                .unwrap()
                .rect;
            rect[1] + rect[3]
        };
        assert!((bottom("job-217") - bottom("job-details-217") - 12.0).abs() < 1.0);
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
    fn library_and_queue_switch_through_the_sidebar_in_both_sizes() {
        let mut app = demo(false);
        for collapsed in [false, true] {
            assert_eq!(app.state.sidebar_collapsed, collapsed);
            let (_, link_y) = app.find("open-web").unwrap();
            let (_, queue_y) = app.find("queue").unwrap();
            let (_, toggle_y) = app.find("toggle-sidebar").unwrap();
            assert!(link_y > queue_y + 300.0);
            assert!(queue_y > toggle_y + 60.0);
            for (key, queue_open) in [("queue", true), ("library", false)] {
                click(&mut app, key);
                assert_eq!(app.state.queue_open, queue_open);
                let (current, previous) = if queue_open {
                    ("queue-page", "library-page")
                } else {
                    ("library-page", "queue-page")
                };
                let nodes = app.elements();
                assert!(
                    nodes.iter().any(|node| {
                        node.key.as_deref() == Some(current) && node.opacity == 1.0
                    })
                );
                assert!(
                    !nodes
                        .iter()
                        .any(|node| node.key.as_deref() == Some(previous))
                );
            }
            click(&mut app, "toggle-sidebar");
        }
        assert!(!app.state.sidebar_collapsed);
        assert!(app.state.project.is_none());
    }

    #[test]
    fn keyboard_shortcuts_toggle_the_sidebar_and_switch_views() {
        let mut app = demo(false);
        let sidebar_width = |app: &Runtime<State>| {
            app.elements()
                .into_iter()
                .find(|node| node.key.as_deref() == Some("navigation-sidebar"))
                .unwrap()
                .rect[2]
        };
        assert_eq!(sidebar_width(&app), 164.0);

        click(&mut app, "library-search");
        assert!(
            app.elements()
                .iter()
                .any(|node| node.focused && node.path.contains("library-search"))
        );
        cmd_key(&mut app, 'b');
        assert!(app.state.sidebar_collapsed);
        app.settle_all();
        app.frame(0.0);
        assert_eq!(sidebar_width(&app), 52.0);

        app.key(KeyEvent {
            key: Key::Command('b'),
            mods: Mods {
                cmd: true,
                shift: true,
                ..Mods::default()
            },
        });
        app.frame(1.0 / 60.0);
        assert!(app.state.sidebar_collapsed);
        cmd_key(&mut app, 'b');
        assert!(!app.state.sidebar_collapsed);
        app.settle_all();
        app.frame(0.0);
        assert_eq!(sidebar_width(&app), 164.0);

        cmd_key(&mut app, '2');
        assert!(app.state.queue_open);
        assert!(app.find("queue-page").is_some());
        assert!(app.find("library-page").is_none());

        cmd_key(&mut app, '1');
        assert!(!app.state.queue_open);
        assert!(app.find("library-page").is_some());
        assert!(app.find("queue-page").is_none());

        click(&mut app, "title-Local drive-Example Movie (1976)");
        assert!(app.state.project.is_some());
        cmd_key(&mut app, '1');
        assert!(app.state.project.is_none());
        assert!(app.find("library-page").is_some());

        click(&mut app, "title-Local drive-Example Movie (1976)");
        assert!(app.state.project.is_some());
        cmd_key(&mut app, '2');
        assert!(app.state.queue_open);
        cmd_key(&mut app, '1');
        assert!(!app.state.queue_open);
        assert!(app.state.project.is_some());
    }

    #[test]
    fn cmd_f_focuses_the_library_search_when_the_library_is_open() {
        let mut app = demo(false);
        assert!(
            !app.elements()
                .iter()
                .any(|node| node.focused && node.path.contains("library-search"))
        );
        cmd_key(&mut app, 'f');
        assert!(
            app.elements()
                .iter()
                .any(|node| node.focused && node.path.contains("library-search"))
        );
        app.key(KeyEvent {
            key: Key::Text("a".into()),
            mods: Mods::default(),
        });
        app.frame(1.0 / 60.0);
        assert_eq!(app.state.query.text, "a");

        cmd_key(&mut app, '2');
        assert!(app.state.queue_open);
        cmd_key(&mut app, 'f');
        assert!(app.state.queue_open);
        assert!(app.find("queue-page").is_some());

        cmd_key(&mut app, '1');
        click(&mut app, "title-Local drive-Example Movie (1976)");
        assert!(app.state.project.is_some());
        cmd_key(&mut app, 'f');
        assert!(app.state.project.is_some());
        assert!(
            !app.elements()
                .iter()
                .any(|node| node.path.contains("library-search"))
        );
    }

    #[test]
    fn both_shelves_are_visible_and_project_sections_collapse_independently() {
        let mut app = demo(false);
        assert!(app.find("title-Local drive-Example Movie (1976)").is_some());
        assert!(app.find("title-Jellyfin-Example Movie (1976)").is_some());
        assert!(app.find("files-raw-trigger").is_none());
        assert!(app.find("files-compressed-trigger").is_none());
        click(&mut app, "title-Jellyfin-Example Movie (1976)");
        let project = app.state.project.as_ref().unwrap();
        assert_eq!(project.side, Side::Remote);
        assert!(project.raw_open && project.compressed_open);
        assert!(app.find("file-search").is_none());
        assert!(app.find("not-on-jellyfin").is_none());
        click(&mut app, "files-raw-trigger");
        let project = app.state.project.as_ref().unwrap();
        assert!(!project.raw_open && project.compressed_open);
        click(&mut app, "files-compressed-trigger");
        let project = app.state.project.as_ref().unwrap();
        assert!(!project.raw_open && !project.compressed_open);
        click(&mut app, "files-raw-trigger");
        let project = app.state.project.as_ref().unwrap();
        assert!(project.raw_open && !project.compressed_open);
        click(&mut app, "back-library");
        assert!(app.state.project.is_none());
        assert!(app.find("files-raw-trigger").is_none());
        let indicator_x = |app: &Runtime<State>| {
            app.elements()
                .into_iter()
                .find(|node| {
                    node.key.as_deref() == Some("indicator") && node.path.contains("library-kind")
                })
                .unwrap()
                .rect[0]
        };
        let movies_x = indicator_x(&app);
        click(&mut app, "tv");
        assert_eq!(app.state.kind, Kind::Tv);
        assert!(app.find("title-Local drive-Example Movie (1976)").is_none());
        app.frame(0.05);
        let sliding_x = indicator_x(&app);
        app.settle_all();
        app.frame(0.0);
        assert!(movies_x < sliding_x && sliding_x < indicator_x(&app));
        click(&mut app, "movies");
        assert_eq!(app.state.kind, Kind::Movie);
        assert!(app.find("title-Local drive-Example Movie (1976)").is_some());
        let local_heading_y = |app: &Runtime<State>| {
            app.elements()
                .into_iter()
                .find(|node| node.text.as_deref() == Some("Local"))
                .unwrap()
                .rect[1]
        };
        let header_y = local_heading_y(&app);
        click(&mut app, "local-only");
        assert!(app.state.local_only);
        assert!(app.find("title-Jellyfin-Example Movie (1976)").is_none());
        assert_eq!(local_heading_y(&app), header_y);
        app.state.missing.value = Some(
            [(
                "Example Movie (1976)".into(),
                media_client::MissingCopies {
                    raw: 1,
                    compressed: 0,
                },
            )]
            .into_iter()
            .collect(),
        );
        app.invalidate();
        app.frame(1.0 / 60.0);
        assert!(app.find("title-Local drive-Example Movie (1976)").is_some());
        assert_eq!(local_heading_y(&app), header_y);
        click(&mut app, "local-only");
        assert!(!app.state.local_only);
        assert!(app.find("title-Jellyfin-Example Movie (1976)").is_some());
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
        state.detail.value.as_mut().unwrap().files[0].source = Some(media_client::Source {
            kind: "recorded".into(),
            path: Some("raw/movie/Example Movie/Source.mkv".into()),
            file_id: None,
        });
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut app = Runtime::new(state, view::app, (1000.0, 760.0), env);
        app.frame(0.0);
        let shows_source = |app: &Runtime<State>| {
            app.elements().iter().any(|node| {
                node.text
                    .as_deref()
                    .is_some_and(|text| text.contains("Source.mkv"))
            })
        };
        assert!(!shows_source(&app));
        let path = "compressed/movie/Example Movie/Example Movie - CRF 18.mp4";
        click(&mut app, "info-local");
        let info = app.state.active_inspection().unwrap();
        assert_eq!(info.side, Side::Local);
        assert_eq!(info.copy.revision, "demo");
        assert!(shows_source(&app));
        click(&mut app, "info-remote");
        assert_eq!(app.state.inspections.len(), 2);
        assert_eq!(app.state.active_inspection().unwrap().side, Side::Remote);
        assert!(shows_source(&app));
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

    #[test]
    fn file_cards_share_one_height_and_active_job_menu_sits_above_its_ring() {
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut state = State::new();
        state.fixture_project();
        if let Some(job) = state
            .jobs
            .value
            .as_mut()
            .and_then(|page| page.jobs.first_mut())
            .and_then(|job| job.media.as_mut())
        {
            job.kind = Some("vmaf".into());
        }
        {
            let detail = state.detail.value.as_mut().unwrap();
            detail.files[0].remote = None;
            detail.files.push(media_client::TitleFile {
                id: "compressed/poster".into(),
                name: "poster.jpg".into(),
                tree: media_client::Tree::Compressed,
                local: None,
                remote: Some(media_client::FileCopy {
                    path: "compressed/movie/Example Movie/poster.jpg".into(),
                    revision: "poster".into(),
                    bytes: 241_600,
                    ..Default::default()
                }),
                source: None,
                check: None,
            });
        }
        let mut app = Runtime::new(state, view::app, (1000.0, 760.0), env);
        app.frame(0.0);
        let rect = |app: &Runtime<State>, key: &str| {
            app.elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some(key) && !element.exiting)
                .unwrap_or_else(|| panic!("{key} is not mounted"))
                .rect
        };
        let card = rect(&app, "info-local");
        let trigger = rect(&app, "copy-actions-card-local-compressed-example");
        let ring = rect(&app, "job-ring-217");
        assert!(trigger[1] + trigger[3] <= ring[1]);
        assert!(((trigger[0] + trigger[2] / 2.0) - (ring[0] + ring[2] / 2.0)).abs() < 0.5);
        assert!(trigger[1] >= card[1] && trigger[1] + trigger[3] <= card[1] + card[3]);

        let mut idle_state = State::new();
        idle_state.fixture_project();
        idle_state.jobs.value.as_mut().unwrap().jobs.clear();
        let mut idle = Runtime::new(idle_state, view::app, (1000.0, 760.0), env);
        idle.frame(0.0);
        let idle_card = rect(&idle, "info-local");

        let cards_for = |key: &str| {
            app.elements()
                .into_iter()
                .filter(|element| !element.exiting && element.key.as_deref() == Some(key))
                .map(|element| element.rect)
                .collect::<Vec<_>>()
        };
        let locals = cards_for("info-local");
        let remotes = cards_for("info-remote");
        assert_eq!(locals.len(), 2);
        assert_eq!(remotes.len(), 2);
        for (name, cards) in [("local", &locals), ("remote", &remotes)] {
            for card in cards {
                assert!(
                    (card[0] - cards[0][0]).abs() < 0.5,
                    "{name} cards are not aligned: {cards:?}"
                );
                assert!(
                    (card[2] - cards[0][2]).abs() < 0.5,
                    "{name} card widths differ: {cards:?}"
                );
                assert!(
                    (card[3] - idle_card[3]).abs() < 0.5,
                    "{name} card {card:?} differs in height from {idle_card:?}"
                );
            }
        }
        assert!(
            (locals[0][2] - remotes[0][2]).abs() < 0.5,
            "local {locals:?} and remote {remotes:?} widths differ"
        );
    }
}
