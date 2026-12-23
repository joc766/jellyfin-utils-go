use std::sync::Arc;

use media_client::{Job, Kind, Side, Title, Tree};
use rune::tok::{self, type_};
use rune::{
    Align, El, GrowthSpec, Pixels, ScrollSpec, Spring, SurfaceFit, TextEdit, col, el, row, text,
    text_input,
};

use crate::icons;
use crate::state::State;
use crate::view::{
    button, glyph, heading, icon_button, icon_text_button, interactive, load_status, muted, size,
    theme,
};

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
        .child(icon_text_button(
            "movies",
            "Movies",
            &icons::FILM,
            s.kind == Kind::Movie,
            |s| s.browse(Kind::Movie),
        ))
        .child(icon_text_button(
            "tv",
            "TV shows",
            &icons::TV,
            s.kind == Kind::Tv,
            |s| s.browse(Kind::Tv),
        ))
        .child(
            search_field(
                "library-search",
                "Search local and remote titles",
                &s.query,
                |s: &mut State| &mut s.query,
            )
            .w(260.0),
        )
        .child(el().grow(1.0))
        .child(icon_text_button(
            "local-only",
            "Local only",
            &icons::LOCAL,
            s.local_only,
            State::toggle_local_only,
        ))
        .child(icon_button(
            "refresh-library",
            "Refresh library",
            &icons::REFRESH,
            State::reload_library,
        ));

    col()
        .grow(1.0)
        .min_h(0.0)
        .gap(9.0)
        .motion(Spring::new(0.14, 0.0))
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
                                        cards = cards.child(
                                            el().grow(1.0).min_w(0.0).padding(10.0).a11y_hidden(),
                                        );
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
    candidates.retain(|title| {
        !(side == Side::Local && title.artwork_only)
            && (title.raw || title.compressed)
            && (!s.local_only || missing_text(s, title).is_some())
            && (title.folder.to_lowercase().contains(&query)
                || title.raw_folder.to_lowercase().contains(&query)
                || title.compressed_folder.to_lowercase().contains(&query)
                || s.movie(title)
                    .is_some_and(|m| m.title.to_lowercase().contains(&query)))
    });
    candidates
}

fn missing_text(s: &State, title: &Title) -> Option<String> {
    let counts = s
        .missing
        .value
        .as_ref()
        .and_then(|counts| counts.get(&title.folder))?;
    match (counts.count(Tree::Raw), counts.count(Tree::Compressed)) {
        (0, 0) => None,
        (raw, 0) => Some(format!("{raw} Raw missing from Jellyfin")),
        (0, compressed) => Some(format!("{compressed} Compressed missing from Jellyfin")),
        (raw, compressed) => Some(format!(
            "{raw} Raw · {compressed} Compressed missing from Jellyfin"
        )),
    }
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
                .child(glyph(
                    if side == Side::Local {
                        &icons::LOCAL
                    } else {
                        &icons::REMOTE
                    },
                    17.0,
                    theme().text,
                ))
                .child(heading(label))
                .child(muted(count.to_string()).grow(1.0))
                .child(muted(location)),
        )
        .children(status.or_else(|| (count == 0).then(|| muted("No titles match this view."))))
}

fn card(s: &State, side: Side, title: &Title) -> El {
    let movie = s.movie(title);
    let label = movie.map_or_else(|| title.name(), |m| &m.title);
    let version = match (title.raw, title.compressed) {
        (true, true) => "Raw + Compressed",
        (true, false) => "Raw",
        (false, true) => "Compressed",
        (false, false) => "No local video",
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
    if s.local_only
        && let Some(missing) = missing_text(s, title)
    {
        labels = labels.child(muted(missing));
    }
    let active_job = s.jobs.value.iter().flat_map(|page| &page.jobs).find(|job| {
        !job.finished
            && job.media.as_ref().is_some_and(|media| {
                let folders = [&title.folder, &title.raw_folder, &title.compressed_folder];
                let remote = media.kind.as_deref() == Some("download");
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
    });
    if let Some(job) = active_job {
        let status_key = format!("title-job-{side}-{}", title.folder);
        labels = labels.child(if job.status == "queued" {
            let accent = tok::accent(0, true);
            el().key(status_key)
                .label("Queued")
                .w_fit()
                .h(21.0)
                .px(8.0)
                .gap(4.0)
                .items_center()
                .radius(10.5)
                .fill(accent.alpha(0.16))
                .border(1.0, accent.alpha(0.30))
                .child(glyph(&icons::CLOCK, 12.0, accent).a11y_hidden())
                .child(text("Queued").font(type_::LABEL).color(accent))
        } else {
            muted(job_text(job)).key(status_key)
        });
    } else if side == Side::Local
        && let Some(movie) = movie
    {
        let bytes: u64 = movie
            .files
            .iter()
            .flat_map(|files| files.values())
            .flat_map(|file| {
                [
                    file.raw_revision
                        .as_ref()
                        .filter(|rev| !rev.is_empty())
                        .and(file.raw_bytes),
                    file.output_revision
                        .as_ref()
                        .filter(|rev| !rev.is_empty())
                        .and(file.output_bytes),
                ]
            })
            .flatten()
            .sum();
        if bytes != 0 {
            labels = labels.child(muted(format!("{} local", size(bytes))));
        }
    }
    let running = active_job
        .is_some_and(|job| !matches!(job.status.as_str(), "queued" | "paused") && !job.cleaning_up);
    let poster = s.shelf(side).posters.get(&title.folder);
    let open = title.clone();
    let card = row()
        .key(format!("title-{side}-{}", title.folder))
        .grow(1.0)
        .min_w(0.0)
        .padding(10.0)
        .items_center()
        .gap(12.0)
        .radius(11.0)
        .fill(theme().control_track);
    let card = if running {
        let accent = tok::accent(0, true);
        card.linear_gradient(0.0, [(0.0, accent.alpha(0.22)), (1.0, accent.alpha(0.07))])
            .border(1.0, accent.alpha(0.30))
    } else {
        card
    };
    interactive(
        card.role("button")
            .label(format!("{label} · {side} · {version}"))
            .focusable(true)
            .on_press(move |s: &mut State| s.open_project(open.clone(), side))
            .child(image(poster, (55.0, 82.0), "Poster"))
            .child(labels),
    )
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

pub fn version_tabs(tree: Tree) -> El {
    row()
        .gap(4.0)
        .padding(3.0)
        .radius(8.0)
        .fill(theme().bg)
        .role("tablist")
        .label("Title file version")
        .children(
            [("raw", Tree::Raw), ("compressed", Tree::Compressed)]
                .into_iter()
                .map(|(key, target)| {
                    button(key, tree_name(target), tree == target, move |s| {
                        if let Some(project) = &mut s.project {
                            project.tree = target;
                        }
                    })
                    .role("tab")
                    .a11y_selected(tree == target)
                }),
        )
}

pub fn search_field(
    key: &'static str,
    label: &'static str,
    field: &TextEdit,
    on_edit: impl Fn(&mut State) -> &mut TextEdit + 'static,
) -> El {
    row()
        .items_center()
        .gap(6.0)
        .h(34.0)
        .px(9.0)
        .radius(7.0)
        .fill(theme().control_track)
        .child(glyph(&icons::SEARCH, 15.0, theme().text_secondary))
        .child(
            text_input(field, type_::BODY)
                .key(key)
                .label(label)
                .placeholder(label, theme().text_secondary)
                .single_line()
                .align_y(Align::Center)
                .grow(1.0)
                .min_w(0.0)
                .on_edit(on_edit),
        )
}
