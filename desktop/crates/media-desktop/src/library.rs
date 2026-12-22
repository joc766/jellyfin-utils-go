use std::sync::Arc;

use media_client::{Job, Kind, Side, Title, Tree};
use rune::tok::type_;
use rune::{El, GrowthSpec, Pixels, ScrollSpec, SurfaceFit, TextEdit, col, el, row, text_input};

use crate::state::State;
use crate::view::{button, heading, load_status, muted, size, theme};

const CARD_ROW: f32 = 114.0;
const SHELF_HEADER: f32 = 56.0;

enum ShelfRow {
    Heading(Side, usize),
    Cards(Side, Vec<Title>),
}

pub fn page(s: &State) -> El {
    let mut rows = Vec::new();
    for side in [Side::Local, Side::Remote] {
        if side == Side::Remote && s.local_only {
            break;
        }
        let titles = matching_titles(s, side);
        rows.push(ShelfRow::Heading(side, titles.len()));
        rows.extend(
            titles
                .chunks(2)
                .map(|titles| ShelfRow::Cards(side, titles.to_vec())),
        );
    }
    let rows = Arc::new(rows);
    let keys = rows.clone();
    let heights = rows.clone();
    let controls = row()
        .gap(8.0)
        .items_center()
        .child(button("movies", "Movies", s.kind == Kind::Movie, |s| {
            s.browse(Kind::Movie)
        }))
        .child(button("tv", "TV shows", s.kind == Kind::Tv, |s| {
            s.browse(Kind::Tv)
        }))
        .child(version_tabs(s.tree, false))
        .child(
            search_field("library-search", "Search local and remote titles", &s.query)
                .on_edit(|s: &mut State| &mut s.query)
                .grow(1.0)
                .min_w(100.0),
        )
        .child(button(
            "local-only",
            "Local only",
            s.local_only,
            State::toggle_local_only,
        ))
        .child(button(
            "refresh-library",
            "Refresh",
            false,
            State::reload_library,
        ));

    col()
        .grow(1.0)
        .min_h(0.0)
        .gap(9.0)
        .child(heading("Library"))
        .child(controls)
        .child(
            col()
                .key("library-scroll")
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .on_scroll_offset_state(|s: &mut State, position, tx| {
                    if std::mem::take(&mut s.restore_library_scroll) {
                        tx.scroll_to_instant("library-scroll", 0.0, s.library_scroll);
                    } else {
                        s.library_scroll = position.offset[1];
                    }
                    tx.live_only();
                })
                .child(
                    col()
                        .w_full()
                        .growth(GrowthSpec::default())
                        .virtual_rows(
                            rows.len(),
                            CARD_ROW,
                            move |_: &State, i| match &keys[i] {
                                ShelfRow::Heading(side, _) => format!("shelf-{side}").into(),
                                ShelfRow::Cards(side, titles) => {
                                    format!("{side}/{}", titles[0].folder).into()
                                }
                            },
                            move |s: &State, i| match &rows[i] {
                                ShelfRow::Heading(side, count) => shelf_heading(s, *side, *count),
                                ShelfRow::Cards(side, titles) => {
                                    let mut cards = row().h(CARD_ROW).w_full().gap(10.0).py(4.0);
                                    cards = cards
                                        .children(titles.iter().map(|title| card(s, *side, title)));
                                    if titles.len() == 1 {
                                        cards = cards.child(el().grow(1.0).min_w(0.0));
                                    }
                                    cards
                                }
                            },
                        )
                        .virtual_row_heights(move |_: &State, i| match heights[i] {
                            ShelfRow::Heading(..) => SHELF_HEADER,
                            ShelfRow::Cards(..) => CARD_ROW,
                        }),
                ),
        )
}

fn matching_titles(s: &State, side: Side) -> Vec<Title> {
    let query = s.query.text.trim().to_lowercase();
    let shelf = s.shelf(side);
    let mut candidates = shelf.titles.value.clone().unwrap_or_default();
    if side == Side::Local
        && s.tree == Tree::Raw
        && !s.local_only
        && let Some(movies) = s
            .catalog
            .value
            .as_ref()
            .and_then(|catalog| catalog.movies.as_ref())
    {
        for movie in movies {
            if !candidates.iter().any(|title| {
                [&title.folder, &title.raw_folder, &title.compressed_folder]
                    .contains(&&movie.folder)
            }) {
                candidates.push(Title {
                    folder: movie.folder.clone(),
                    ..Title::default()
                });
            }
        }
        candidates.sort_by_cached_key(|title| title.folder.to_lowercase());
    }
    candidates.retain(|title| {
        let draft = side == Side::Local && s.tree == Tree::Raw && !title.compressed && !title.raw;
        !(side == Side::Local && title.artwork_only)
            && (title.has_tree(s.tree) || draft)
            && (!s.local_only || missing_count(s, title) > 0)
            && (title.folder.to_lowercase().contains(&query)
                || title.raw_folder.to_lowercase().contains(&query)
                || title.compressed_folder.to_lowercase().contains(&query)
                || s.movie(title)
                    .is_some_and(|m| m.title.to_lowercase().contains(&query)))
    });
    candidates
}

fn missing_count(s: &State, title: &Title) -> usize {
    s.missing
        .value
        .as_ref()
        .and_then(|counts| counts.get(&title.folder))
        .map_or(0, |counts| counts.count(s.tree))
}

fn shelf_heading(s: &State, side: Side, count: usize) -> El {
    let (label, location) = match side {
        Side::Local => ("Local", "On this Mac"),
        Side::Remote => ("Remote", "On the Jellyfin server"),
    };
    let shelf = s.shelf(side);
    let status = if s.local_only {
        load_status(&s.missing, "Jellyfin comparison")
            .or_else(|| load_status(&shelf.titles, "local titles"))
    } else {
        load_status(&shelf.titles, "titles")
    };
    col()
        .h(SHELF_HEADER)
        .justify_center()
        .gap(4.0)
        .role("group")
        .label(format!("{label} titles"))
        .child(
            row()
                .items_center()
                .gap(8.0)
                .child(heading(label))
                .child(muted(count.to_string()).grow(1.0))
                .child(muted(location)),
        )
        .children(status.or_else(|| (count == 0).then(|| muted("No titles match this view."))))
}

fn card(s: &State, side: Side, title: &Title) -> El {
    let movie = s.movie(title);
    let label = movie.map_or_else(|| title.name(), |m| &m.title);
    let version = if title.has_tree(s.tree) {
        tree_name(s.tree)
    } else {
        "No local video"
    };
    let subtitle = movie
        .and_then(|m| m.year.as_ref())
        .map_or_else(|| version.to_owned(), |year| format!("{year} · {version}"));
    let mut labels = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(5.0)
        .child(heading(label))
        .child(muted(subtitle));
    if s.local_only {
        labels = labels.child(muted(format!(
            "{} {} missing from Jellyfin",
            missing_count(s, title),
            tree_name(s.tree)
        )));
    }
    if let Some(job) = s.jobs.value.iter().flat_map(|page| &page.jobs).find(|job| {
        !job.finished
            && job.media.as_ref().is_some_and(|media| {
                let folders = [&title.folder, &title.raw_folder, &title.compressed_folder];
                let remote = media.kind.as_deref() == Some("transfer");
                (side == Side::Remote) == remote
                    && (media
                        .folder
                        .as_ref()
                        .is_some_and(|folder| !folder.is_empty() && folders.contains(&folder))
                        || media
                            .browse_path
                            .as_deref()
                            .and_then(|path| path.split('/').nth(2))
                            .is_some_and(|folder| folders.iter().any(|name| *name == folder)))
            })
    }) {
        labels = labels.child(muted(job_text(job)));
    } else if side == Side::Local
        && let Some(movie) = movie
    {
        let bytes: u64 = movie
            .files
            .iter()
            .flat_map(|files| files.values())
            .filter_map(|file| match s.tree {
                Tree::Raw => file
                    .raw_revision
                    .as_ref()
                    .filter(|rev| !rev.is_empty())
                    .and(file.raw_bytes),
                Tree::Compressed => file
                    .output_revision
                    .as_ref()
                    .filter(|rev| !rev.is_empty())
                    .and(file.output_bytes),
            })
            .sum();
        if bytes != 0 {
            labels = labels.child(muted(format!("{} local", size(bytes))));
        }
    }
    if s.tree == Tree::Compressed
        && let [score] = title.vmaf.as_slice()
    {
        labels = labels.child(muted(format!(
            "VMAF {:.2} · {}",
            score.score,
            if score.full { "Full" } else { "Sample" }
        )));
    }
    let poster = s.shelf(side).posters.get(&title.folder);
    let open = title.clone();
    row()
        .key(format!("title-{side}-{}", title.folder))
        .grow(1.0)
        .min_w(0.0)
        .padding(10.0)
        .items_center()
        .gap(12.0)
        .radius(11.0)
        .fill(theme().control_track)
        .role("button")
        .label(format!("{label} · {side} · {version}"))
        .focusable(true)
        .on_press(move |s: &mut State| s.open_project(open.clone(), side))
        .child(image(poster, (55.0, 82.0), "Poster"))
        .child(labels)
}

pub fn job_text(job: &Job) -> String {
    match (job.status.as_str(), job.encode_pass) {
        ("running", Some(pass)) if pass > 0 => format!("Pass {pass} of 2 · {:.0}%", job.percent),
        ("running", _) => format!("Running · {:.0}%", job.percent),
        (status, _) => status.into(),
    }
}

pub fn image(pixels: Option<&Pixels>, size: (f32, f32), label: &str) -> El {
    let panel = el().size(size.0, size.1).radius(7.0).fill(theme().bg);
    if let Some(pixels) = pixels {
        panel
            .role("img")
            .label(label.to_owned())
            .pixels_fit(pixels, SurfaceFit::Fit)
    } else {
        panel.center().child(muted(label))
    }
}

pub fn tree_name(tree: Tree) -> &'static str {
    match tree {
        Tree::Raw => "Raw",
        Tree::Compressed => "Compressed",
    }
}

pub fn version_tabs(tree: Tree, project: bool) -> El {
    row()
        .gap(4.0)
        .padding(3.0)
        .radius(8.0)
        .fill(theme().bg)
        .role("tablist")
        .label(if project {
            "Title file version"
        } else {
            "Library version"
        })
        .children(
            [("raw", Tree::Raw), ("compressed", Tree::Compressed)]
                .into_iter()
                .map(|(key, target)| {
                    button(key, tree_name(target), tree == target, move |s| {
                        if project {
                            if let Some(project) = &mut s.project {
                                project.tree = target;
                            }
                        } else {
                            s.tree = target;
                        }
                    })
                    .role("tab")
                    .a11y_selected(tree == target)
                }),
        )
}

pub fn search_field(key: &'static str, label: &'static str, field: &TextEdit) -> El {
    text_input(field, type_::BODY)
        .key(key)
        .label(label)
        .placeholder(label, theme().text_secondary)
        .single_line()
        .h(34.0)
        .px(9.0)
        .radius(7.0)
        .fill(theme().control_track)
}
