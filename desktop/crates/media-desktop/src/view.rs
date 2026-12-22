use std::sync::Arc;

use media_client::{FileCopy, Job, JobAction, Kind, Side, Title, TitleFile, Tree};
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
    let locations = row()
        .w_full()
        .gap(8.0)
        .role("tablist")
        .label("Library location")
        .child(location_tab(
            "local",
            "Local drive",
            "SanDisk on the Mac mini",
            s.side == Side::Local,
            |s| s.browse(s.kind, Side::Local),
        ))
        .child(location_tab(
            "remote",
            "Jellyfin",
            "Remote library",
            s.side == Side::Remote,
            |s| s.browse(s.kind, Side::Remote),
        ));
    let mut filters = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(button("raw", "Raw", s.tree == Tree::Raw, |s| {
            s.browse_tree(Tree::Raw)
        }))
        .child(button(
            "compressed",
            "Compressed",
            s.tree == Tree::Compressed,
            |s| s.browse_tree(Tree::Compressed),
        ))
        .child(el().grow(1.0))
        .child(button("movies", "Movies", s.kind == Kind::Movie, |s| {
            s.browse(Kind::Movie, s.side)
        }))
        .child(button("tv", "TV Shows", s.kind == Kind::Tv, |s| {
            s.browse(Kind::Tv, s.side)
        }))
        .child(button(
            "refresh-library",
            "Refresh",
            false,
            State::reload_library,
        ));
    if s.side == Side::Local {
        filters = filters.child(button(
            "local-only",
            "Local only",
            s.local_only,
            State::toggle_local_only,
        ));
    }
    col()
        .grow(1.0)
        .min_h(0.0)
        .gap(10.0)
        .child(locations)
        .child(filters)
        .child(
            row()
                .grow(1.0)
                .min_h(0.0)
                .min_w(0.0)
                .gap(16.0)
                .child(title_list(s))
                .child(inspector(s)),
        )
}

fn location_tab(
    key: &'static str,
    title: &'static str,
    description: &'static str,
    selected: bool,
    action: impl Fn(&mut State) + 'static,
) -> El {
    col()
        .key(key)
        .role("tab")
        .label(title)
        .a11y_selected(selected)
        .focusable(true)
        .on_press(action)
        .grow(1.0)
        .h(60.0)
        .radius(8.0)
        .padding(9.0)
        .gap(2.0)
        .fill(if selected {
            tok::accent(0, true).alpha(0.35)
        } else {
            theme().control_track
        })
        .child(body(title))
        .child(muted(description))
}

fn tree_name(tree: Tree) -> &'static str {
    match tree {
        Tree::Raw => "Raw",
        Tree::Compressed => "Compressed",
    }
}

fn title_list(s: &State) -> El {
    let query = s.query.text.trim().to_lowercase();
    let local_only = s.side == Side::Local && s.local_only;
    let titles = Arc::new(
        s.titles
            .value
            .iter()
            .flatten()
            .filter(|title| {
                !(s.side == Side::Local && title.artwork_only)
                    && title.has_tree(s.tree)
                    && (!local_only
                        || s.missing
                            .value
                            .as_ref()
                            .and_then(|counts| counts.get(&title.folder))
                            .is_some_and(|counts| counts.count(s.tree) != 0))
                    && [&title.folder, &title.raw_folder, &title.compressed_folder]
                        .iter()
                        .any(|folder| folder.to_lowercase().contains(&query))
            })
            .cloned()
            .collect::<Vec<_>>(),
    );
    let keys = titles.clone();
    let mut sidebar = col()
        .w(350.0)
        .min_h(0.0)
        .gap(8.0)
        .child(heading(format!("{} · {}", s.side, tree_name(s.tree))))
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
    if local_only && let Some(status) = load_status(&s.missing, "Jellyfin comparison") {
        sidebar = sidebar.child(status);
    }
    if s.titles.value.is_some() && (!local_only || s.missing.value.is_some()) {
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
                88.0,
                move |_: &State, i| keys[i].folder.clone().into(),
                move |s: &State, i| title_row(s, &titles[i]),
            )),
    )
}

fn title_row(s: &State, title: &Title) -> El {
    let folder = title.folder.clone();
    let label = title.name();
    let selected = s.folder.as_ref() == Some(&title.folder);
    let versions = tree_name(s.tree);
    let subtitle = if s.local_only && s.side == Side::Local {
        let missing = s
            .missing
            .value
            .as_ref()
            .and_then(|counts| counts.get(&title.folder))
            .map_or(0, |counts| counts.count(s.tree));
        format!("{missing} {versions} missing from Jellyfin")
    } else {
        versions.into()
    };
    let poster = el()
        .size(47.0, 70.0)
        .radius(5.0)
        .fill(theme().bg)
        .a11y_hidden();
    let poster = if let Some(image) = s.posters.get(&title.folder) {
        poster.pixels_fit(image, SurfaceFit::Fit)
    } else {
        poster
            .center()
            .child(muted(if s.kind == Kind::Movie { "Film" } else { "TV" }))
    };
    row()
        .w_full()
        .h(82.0)
        .px(9.0)
        .gap(10.0)
        .items_center()
        .radius(6.0)
        .role("button")
        .label(format!("{label}, {versions}"))
        .a11y_selected(selected)
        .focusable(true)
        .fill(if selected {
            tok::accent(0, true).alpha(0.30)
        } else {
            theme().control_track
        })
        .on_press(move |s: &mut State| s.select_title(Some(folder.clone())))
        .child(poster)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(4.0)
                .child(body(label))
                .child(muted(subtitle)),
        )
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
    let label = s
        .titles
        .value
        .iter()
        .flatten()
        .find(|entry| &entry.folder == title)
        .map_or(title.as_str(), Title::name);
    pane = pane.child(heading(label)).child(muted(format!(
        "{} files · browsing {}",
        tree_name(s.tree),
        s.side
    )));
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
    for inventory in detail.inventories.iter().filter(|i| i.tree == s.tree) {
        for (side, error) in [
            (Side::Local, &inventory.local_error),
            (Side::Remote, &inventory.remote_error),
        ] {
            if let Some(error) = error {
                files = files.child(muted(format!("{side} / {:?}: {error}", inventory.tree)));
            }
        }
    }
    let mut rows = detail
        .files
        .iter()
        .filter(|file| file.tree == s.tree)
        .peekable();
    if rows.peek().is_none() {
        files = files.child(muted("No files in the available inventory"));
    }
    files = files.children(rows.map(|file| file_row(file, s.side)));
    if s.tree == Tree::Compressed {
        pane = pane.child(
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
        );
    }
    pane.child(files)
}

fn file_row(file: &TitleFile, active: Side) -> El {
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
    let mut copies = [(Side::Local, &file.local), (Side::Remote, &file.remote)];
    if active == Side::Remote {
        copies.reverse();
    }
    for (side, copy) in copies {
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
    if !s.history_open {
        if let Some(error) = &s.queue_error {
            pane = pane.child(body(error));
        }
        if s.queue_busy {
            pane = pane.child(muted("Updating queue…"));
        }
    }
    let mut list = col()
        .key("job-list")
        .grow(1.0)
        .min_h(0.0)
        .gap(5.0)
        .scroll(ScrollSpec::default());
    if let Some(page) = &load.value {
        if s.history_open {
            if page.jobs.is_empty() {
                list = list.child(muted("No job history"));
            }
            list = list.children(page.jobs.iter().map(job_row));
            if let Some(before) = page.next_before_id {
                pane = pane.child(button("older", "Older jobs", false, move |s| {
                    s.load_history(Some(before))
                }));
            }
        } else {
            let waiting: Arc<[u64]> = page
                .jobs
                .iter()
                .filter(|job| job.status == "queued")
                .map(|job| job.id)
                .collect();
            let enabled = !s.queue_busy && s.jobs.error.is_none();
            for (heading, statuses) in [
                ("Running", &["running"][..]),
                ("Waiting", &["queued"][..]),
                (
                    "Paused and stopping",
                    &["paused", "pausing", "cancelling"][..],
                ),
            ] {
                let mut group = page
                    .jobs
                    .iter()
                    .filter(|job| !job.finished && statuses.contains(&job.status.as_str()))
                    .peekable();
                if group.peek().is_some() {
                    list = list.child(body(heading)).children(group.map(|job| {
                        queue_row(job, &waiting, enabled, s.confirm_cancel == Some(job.id))
                    }));
                }
            }
            if page.jobs.iter().all(|job| job.finished) {
                list = list.child(muted("No active or waiting jobs"));
            }
        }
    }
    pane.child(list)
}

fn queue_row(job: &Job, waiting: &Arc<[u64]>, enabled: bool, confirming: bool) -> El {
    let mut card = job_row(job);
    if !enabled || job.cleaning_up || matches!(job.status.as_str(), "pausing" | "cancelling") {
        return card;
    }
    let id = job.id;
    let interruptible = job.transfer_phase.as_deref() != Some("publishing");
    if confirming && interruptible {
        let impact = if job.can_pause {
            "The partial transfer will be discarded."
        } else {
            "The job will stop. A running rip can discard its partial file."
        };
        return card
            .child(body(format!("Cancel job #{id}? {impact}")))
            .child(
                row()
                    .gap(6.0)
                    .child(button("keep-job", "Keep job", false, |s| {
                        s.confirm_cancel = None
                    }))
                    .child(button(
                        "confirm-cancel",
                        "Confirm cancellation",
                        false,
                        move |s| s.queue_action(JobAction::Cancel(id)),
                    )),
            );
    }
    let mut controls = row().gap(6.0);
    if let Some(i) = waiting.iter().position(|&queued| queued == id) {
        for (other, key, label) in [
            (i.checked_sub(1), "up", "Move up"),
            (
                Some(i + 1).filter(|&next| next < waiting.len()),
                "down",
                "Move down",
            ),
        ] {
            if let Some(other) = other {
                let waiting = waiting.clone();
                controls = controls.child(button(key, label, false, move |s| {
                    let before = waiting.to_vec();
                    let mut after = before.clone();
                    after.swap(i, other);
                    s.queue_action(JobAction::Reorder { before, after });
                }));
            }
        }
    }
    if job.status == "paused" {
        controls = controls.child(button("resume", "Resume", false, move |s| {
            s.queue_action(JobAction::Resume(id))
        }));
    } else if job.can_pause && interruptible {
        controls = controls.child(button("pause", "Pause", false, move |s| {
            s.queue_action(JobAction::Pause(id))
        }));
    }
    if interruptible {
        controls = controls.child(button("cancel", "Cancel…", false, move |s| {
            s.confirm_cancel = Some(id)
        }));
    }
    card = card.child(controls);
    card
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
