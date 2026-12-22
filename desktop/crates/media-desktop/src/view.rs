use std::sync::Arc;

use media_client::{FileCopy, Job, Kind, Side, Title, TitleFile, Tree};
use rune::tok::{self, Theme, type_};
use rune::{Cx, El, GrowthSpec, ScrollSpec, SurfaceFit, col, el, row, text, text_input};

use crate::state::{Load, State};

fn theme() -> Theme {
    tok::theme(true)
}

fn heading(label: impl Into<String>) -> El {
    text(label.into())
        .font(type_::TITLE)
        .color(theme().text)
        .truncate()
}

fn body(label: impl Into<String>) -> El {
    text(label.into())
        .font(type_::BODY)
        .color(theme().text)
        .truncate()
}

fn muted(label: impl Into<String>) -> El {
    text(label.into())
        .font(type_::LABEL)
        .color(theme().text_secondary)
        .truncate()
}

fn button(
    key: impl Into<String>,
    label: impl Into<String>,
    selected: bool,
    action: impl Fn(&mut State) + 'static,
) -> El {
    let label = label.into();
    let t = theme();
    el().key(key.into())
        .role("button")
        .label(label.clone())
        .focusable(true)
        .px(10.0)
        .h(32.0)
        .radius(7.0)
        .items_center()
        .fill(if selected {
            tok::accent(0, true).alpha(0.30)
        } else {
            t.control_track
        })
        .on_press(action)
        .child(body(label))
}

fn load_status<T>(state: &Load<T>, label: &str) -> Option<El> {
    if let Some(error) = &state.error {
        let cached = if state.value.is_some() {
            "Showing last result. "
        } else {
            ""
        };
        return Some(muted(format!("{cached}{label}: {error}")));
    }
    if state.value.is_none() {
        return Some(muted(format!("Loading {label}…")));
    }
    None
}

pub fn app(s: &State, _: &mut Cx<State>) -> El {
    let t = theme();
    let active = s.jobs.value.as_ref().map_or(0, |page| {
        page.jobs.iter().filter(|job| !job.finished).count()
    });
    let toolbar = row()
        .gap(8.0)
        .items_center()
        .child(heading("Media Manager").grow(1.0))
        .child(button("library", "Library", !s.queue_open, |s| {
            s.queue_open = false
        }))
        .child(button(
            "queue",
            format!("Queue · {active}"),
            s.queue_open,
            |s| {
                s.queue_open = true;
                s.preview = None;
                s.refresh_jobs();
            },
        ))
        .child(button("open-web", "Open web app", false, |s| s.open_web()));
    let connection = match (&s.connection_error, &s.jobs.error, &s.jobs.value) {
        _ if s.offline => "Offline demo".into(),
        (Some(error), _, _) | (_, Some(error), _) => format!("{} · {error}", s.server),
        (_, _, Some(_)) => format!("Connected · {}", s.server),
        _ => format!("Connecting · {}", s.server),
    };
    col()
        .w_full()
        .h_full()
        .padding(20.0)
        .gap(14.0)
        .fill(t.bg)
        .child(toolbar)
        .child(if s.queue_open { queue(s) } else { library(s) })
        .child(muted(connection))
}

fn library(s: &State) -> El {
    row()
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .gap(16.0)
        .child(title_list(s))
        .child(inspector(s))
}

fn title_list(s: &State) -> El {
    let query = s.query.text.trim().to_lowercase();
    let titles = Arc::new(
        s.titles
            .value
            .iter()
            .flatten()
            .filter(|title| {
                let tree_matches = match s.tree {
                    Some(Tree::Raw) => title.raw,
                    Some(Tree::Compressed) => title.compressed,
                    None => true,
                };
                tree_matches && title.folder.to_lowercase().contains(&query)
            })
            .cloned()
            .collect::<Vec<_>>(),
    );
    let keys = titles.clone();
    let filters = row()
        .gap(6.0)
        .child(button("all", "All", s.tree.is_none(), |s| s.tree = None))
        .child(button("raw", "Raw", s.tree == Some(Tree::Raw), |s| {
            s.tree = Some(Tree::Raw)
        }))
        .child(button(
            "compressed",
            "Compressed",
            s.tree == Some(Tree::Compressed),
            |s| s.tree = Some(Tree::Compressed),
        ));
    let mut sidebar = col()
        .w(350.0)
        .min_h(0.0)
        .gap(8.0)
        .child(
            row()
                .gap(6.0)
                .child(button("movies", "Movies", s.kind == Kind::Movie, |s| {
                    s.browse(Kind::Movie, s.side)
                }))
                .child(button("tv", "TV Shows", s.kind == Kind::Tv, |s| {
                    s.browse(Kind::Tv, s.side)
                })),
        )
        .child(
            row()
                .gap(6.0)
                .child(button("local", "Local drive", s.side == Side::Local, |s| {
                    s.browse(s.kind, Side::Local)
                }))
                .child(button("remote", "Jellyfin", s.side == Side::Remote, |s| {
                    s.browse(s.kind, Side::Remote)
                }))
                .child(button(
                    "refresh-library",
                    "Refresh",
                    false,
                    State::refresh_library,
                )),
        )
        .child(filters)
        .child(
            text_input(&s.query, type_::BODY)
                .key("search")
                .label("Search titles")
                .placeholder("Search titles…", theme().text_secondary)
                .single_line()
                .h(35.0)
                .px(9.0)
                .radius(7.0)
                .fill(theme().control_track)
                .on_edit(|s: &mut State| &mut s.query),
        );
    if let Some(status) = load_status(&s.titles, "titles") {
        sidebar = sidebar.child(status);
    }
    if s.titles.value.is_some() {
        sidebar = sidebar.child(muted(format!("{} titles", titles.len())));
    }
    sidebar.child(
        col()
            .key("titles-scroll")
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(col().w_full().growth(GrowthSpec::default()).virtual_rows(
                titles.len(),
                44.0,
                move |_: &State, i| keys[i].folder.clone().into(),
                move |s: &State, i| title_row(s, &titles[i]),
            )),
    )
}

fn title_row(s: &State, title: &Title) -> El {
    let folder = title.folder.clone();
    let label = title
        .folder
        .split(" [imdbid-")
        .next()
        .unwrap_or(&title.folder);
    let selected = s.folder.as_ref() == Some(&title.folder);
    let versions = match (title.raw, title.compressed) {
        (true, true) => "Raw + Compressed",
        (true, false) => "Raw",
        (false, true) => "Compressed",
        (false, false) => "Empty",
    };
    col()
        .w_full()
        .h(42.0)
        .px(9.0)
        .justify_center()
        .radius(6.0)
        .role("button")
        .label(format!("{label}, {versions}"))
        .focusable(true)
        .fill(if selected {
            tok::accent(0, true).alpha(0.30)
        } else {
            theme().bg
        })
        .on_press(move |s: &mut State| s.select_title(Some(folder.clone())))
        .child(body(label))
        .child(muted(versions))
}

fn inspector(s: &State) -> El {
    let mut pane = col().grow(1.0).min_h(0.0).min_w(0.0).gap(9.0);
    if let Some(preview) = &s.preview {
        let mut controls = row()
            .gap(10.0)
            .items_center()
            .child(heading(&preview.title).grow(1.0));
        if let Some(action) = preview.playback_action() {
            controls = controls.child(button("pause-preview", action, false, |s| {
                if let Some(preview) = &mut s.preview {
                    preview.toggle_pause();
                }
            }));
        }
        return pane
            .child(
                controls.child(button("close-preview", "Close preview", false, |s| {
                    s.preview = None
                })),
            )
            .child(
                el().key("video")
                    .grow(1.0)
                    .min_h(0.0)
                    .w_full()
                    .fill(theme().control_track)
                    .video(&preview.player, SurfaceFit::Fit),
            )
            .child(muted(format!("{} · {}", preview.side, preview.status())));
    }
    let Some(title) = &s.folder else {
        return pane
            .child(heading("Title details"))
            .child(muted("Select a title to inspect its files."));
    };
    pane = pane.child(heading(title));
    if let Some(status) = load_status(&s.detail, "title details") {
        pane = pane.child(status);
    }
    let Some(detail) = &s.detail.value else {
        return pane;
    };
    let mut files = col()
        .key("file-list")
        .grow(1.0)
        .min_h(0.0)
        .gap(5.0)
        .scroll(ScrollSpec::default());
    for inventory in &detail.inventories {
        for (side, error) in [
            (Side::Local, &inventory.local_error),
            (Side::Remote, &inventory.remote_error),
        ] {
            if let Some(error) = error {
                files = files.child(muted(format!("{side} / {:?}: {error}", inventory.tree)));
            }
        }
    }
    for tree in [Tree::Raw, Tree::Compressed] {
        if s.tree.is_some_and(|selected| selected != tree) {
            continue;
        }
        files = files.child(body(format!("{tree:?}")));
        if !detail.files.iter().any(|file| file.tree == tree) {
            files = files.child(muted("No files in the available inventory"));
        }
        for file in detail.files.iter().filter(|file| file.tree == tree) {
            files = files.child(file_row(file));
        }
    }
    pane.child(
        row()
            .gap(5.0)
            .items_center()
            .child(muted("Sample start:"))
            .children([0, 10, 25, 50, 75, 90].into_iter().map(|position| {
                button(
                    format!("sample-{position}"),
                    format!("{position}%"),
                    s.position == position,
                    move |s| s.position = position,
                )
            })),
    )
    .child(files)
}

fn file_row(file: &TitleFile) -> El {
    let mut card = col()
        .key(file.id.clone())
        .padding(8.0)
        .gap(4.0)
        .radius(7.0)
        .fill(theme().control_track)
        .child(body(&file.name));
    if let Some(source) = &file.source {
        let path = source
            .path
            .as_deref()
            .and_then(|path| path.rsplit('/').next());
        card = card.child(muted(path.map_or_else(
            || format!("Raw source: {}", source.kind),
            |path| format!("Raw source ({}) · {path}", source.kind),
        )));
    }
    for (side, copy) in [(Side::Local, &file.local), (Side::Remote, &file.remote)] {
        if let Some(copy) = copy {
            let mut location = row()
                .items_center()
                .gap(6.0)
                .child(muted(format!("{side} · {:.2} GB", copy.bytes as f64 / 1e9)).grow(1.0));
            if file.tree == Tree::Compressed && copy.is_video() {
                location = location.child(preview_button(file, side, copy));
            }
            card = card.child(location);
        }
    }
    card
}

fn preview_button(file: &TitleFile, side: Side, copy: &FileCopy) -> El {
    let name = file.name.clone();
    let copy = copy.clone();
    button(
        format!("play-{side}"),
        format!("Play 12s · {side}"),
        false,
        move |s| {
            s.start_preview(name.clone(), side, &copy);
        },
    )
}

fn queue(s: &State) -> El {
    let mut pane = col().grow(1.0).min_h(0.0).gap(10.0).child(heading("Queue"));
    let load = if s.history_open { &s.history } else { &s.jobs };
    pane = pane.child(
        row()
            .gap(6.0)
            .child(button("active-jobs", "Active", !s.history_open, |s| {
                s.history_open = false
            }))
            .child(button("history", "History", s.history_open, |s| {
                s.history_open = true;
                s.load_history(None);
            }))
            .child(button("refresh-jobs", "Refresh", false, |s| {
                if s.history_open {
                    s.load_history(None)
                } else {
                    s.refresh_jobs()
                }
            })),
    );
    if let Some(status) = load_status(load, "jobs") {
        pane = pane.child(status);
    }
    let mut list = col()
        .key("job-list")
        .grow(1.0)
        .min_h(0.0)
        .gap(5.0)
        .scroll(ScrollSpec::default());
    if let Some(page) = &load.value {
        let mut jobs = page
            .jobs
            .iter()
            .filter(|job| s.history_open || !job.finished)
            .peekable();
        if jobs.peek().is_none() {
            list = list.child(muted(if s.history_open {
                "No job history"
            } else {
                "No active or waiting jobs"
            }));
        }
        list = list.children(jobs.map(job_row));
        if s.history_open
            && let Some(before) = page.next_before_id
        {
            pane = pane.child(button("older", "Older jobs", false, move |s| {
                s.load_history(Some(before))
            }));
        }
    }
    pane.child(list)
        .child(muted("Read-only monitor · use the web app to manage jobs"))
}

fn job_row(job: &Job) -> El {
    let percent = job.percent.clamp(0.0, 100.0);
    let mut summary = format!("{} · {percent:.1}%", job.status);
    if let Some(seconds) = job.remaining_seconds.filter(|s| *s > 0.0) {
        summary.push_str(&format!(" · {:.0}s remaining", seconds));
    }
    if let Some(rate) = job.transfer_bytes_per_second.filter(|r| *r > 0.0) {
        summary.push_str(&format!(" · {:.1} MB/s", rate / 1e6));
    }
    let mut card = col()
        .key(format!("job-{}", job.id))
        .gap(4.0)
        .padding(9.0)
        .radius(7.0)
        .fill(theme().control_track)
        .child(body(&job.label))
        .child(muted(summary));
    if !job.finished && percent > 0.0 {
        card = card.child(
            row()
                .h(4.0)
                .w_full()
                .radius(2.0)
                .fill(theme().bg)
                .child(
                    el().grow(percent as f32)
                        .radius(2.0)
                        .fill(tok::accent(0, true)),
                )
                .child(el().grow((100.0 - percent) as f32)),
        );
    }
    if let Some(error) = &job.error {
        card = card.child(body(error));
    }
    card
}
