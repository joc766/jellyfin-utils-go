use std::sync::Arc;

use media_client::{Job, Kind, Side, Title, Tree};
use rune::{El, GrowthSpec, Pixels, ScrollSpec, SurfaceFit, TextEdit, Transition, col, el, row};
use rune_kit_core::{
    Badge, ControlSize, IconButton, IconButtonVariant, Menu, MenuItem, Switch, TextInput,
};

use crate::icons;
use crate::state::{State, actions};
use crate::view::{
    glyph, heading, icon_button, interactive, kit, load_status, mobile_header, muted, queued_badge,
    segmented_control, segmented_kit, size, theme,
};

const CARD_ROW: f32 = 114.0;
const SHELF_HEADER: f32 = 56.0;

enum ShelfRow {
    Heading(Side, usize),
    Cards(Side, Vec<Title>),
}

pub fn page(s: &State, compact: bool, layer: &mut Vec<El>) -> El {
    let mut rows = Vec::new();
    for side in [Side::Local, Side::Remote] {
        if side == Side::Remote && s.local_only {
            break;
        }
        let titles = matching_titles(s, side);
        rows.push(ShelfRow::Heading(side, titles.len()));
        rows.extend(
            titles
                .chunks(if compact { 1 } else { 2 })
                .map(|titles| ShelfRow::Cards(side, titles.to_vec())),
        );
    }
    let rows = Arc::new(rows);
    let keys = rows.clone();
    let heights = rows.clone();
    let search = search_field(
        "library-search",
        "Search local and remote titles",
        &s.query,
        false,
        |s: &mut State| &mut s.query,
    );
    let (inline_search, stacked_search) = if compact {
        (None, Some(search.w_full()))
    } else {
        (Some(search.w(260.0)), None)
    };
    let controls = row()
        .gap(8.0)
        .items_center()
        .flex_wrap()
        .child(
            segmented_control(
                &["Movies", "TV Shows"],
                Some(usize::from(s.kind == Kind::Tv)),
            )
            .key("library-kind")
            .label("Library type")
            .segment_key(0, "movies")
            .segment_key(1, "tv")
            .icon(0, &icons::FILM)
            .icon(1, &icons::TV)
            .fit()
            .on_pick(|s: &mut State, index, _| {
                s.browse([Kind::Movie, Kind::Tv][index]);
            })
            .build(segmented_kit())
            .animated_changes(),
        )
        .children(inline_search)
        .child(el().grow(1.0))
        .child(
            Switch::new(s.local_only)
                .label("Local only")
                .on_toggle(State::toggle_local_only)
                .build(kit())
                .key("local-only"),
        )
        .child(icon_button(
            "refresh-library",
            "Refresh library",
            &icons::REFRESH,
            State::reload_library,
        ));

    let page = col()
        .key("library-page")
        .grow(1.0)
        .min_h(0.0)
        .transition(Transition::none())
        .instant_changes()
        .child(
            col()
                .key("library-scroll")
                .w_full()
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
                        .gap(9.0)
                        .pb(if s.running_job().is_some() {
                            84.0
                        } else {
                            12.0
                        })
                        .children(compact.then(|| mobile_header(s)))
                        .child(heading("Library"))
                        .children(stacked_search)
                        .child(controls)
                        .child(
                            col()
                                .w_full()
                                .growth(GrowthSpec::default())
                                .virtual_rows(
                                    rows.len(),
                                    CARD_ROW,
                                    move |_: &State, i| match &keys[i] {
                                        ShelfRow::Heading(side, _) => {
                                            format!("shelf-{side}").into()
                                        }
                                        ShelfRow::Cards(side, titles) => {
                                            format!("{side}/{}", titles[0].folder).into()
                                        }
                                    },
                                    move |s: &State, i| match &rows[i] {
                                        ShelfRow::Heading(side, count) => {
                                            shelf_heading(s, *side, *count)
                                        }
                                        ShelfRow::Cards(side, titles) => {
                                            let mut cards =
                                                row().h(CARD_ROW).w_full().gap(10.0).py(4.0);
                                            cards = cards.children(
                                                titles.iter().map(|title| card(s, *side, title)),
                                            );
                                            if !compact && titles.len() == 1 {
                                                cards = cards.child(
                                                    el().grow(1.0)
                                                        .min_w(0.0)
                                                        .padding(10.0)
                                                        .a11y_hidden(),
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
                ),
        );
    library_actions_overlay(s, layer);
    page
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
        Side::Local => ("Local", "On the media server"),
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
        .pt(7.0)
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
                .child(
                    muted(if shelf.titles.value.is_some() {
                        count.to_string()
                    } else {
                        String::new()
                    })
                    .grow(1.0),
                )
                .child(muted(location)),
        )
        .children(
            status
                .or_else(|| (count == 0).then(|| muted("No titles match this view.")))
                .map(|status| status.key("shelf-status")),
        )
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
    let cleanup_available = side == Side::Local && actions::title_has_cleanup(title, s.kind);
    let mut subtitle_row = row().gap(6.0).items_center().child(muted(subtitle));
    if cleanup_available {
        subtitle_row = subtitle_row.child(
            Badge::new("Empty")
                .icon(&icons::FOLDER)
                .colors(
                    kit().c.layer_03,
                    kit().c.text_muted,
                    Some(kit().c.border_base),
                )
                .build(kit())
                .key(format!("title-empty-{side}-{}", title.folder))
                .w_fit(),
        );
    }
    let mut labels = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(5.0)
        .child(heading(label))
        .child(subtitle_row);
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
            queued_badge("Queued").key(status_key).label("Queued")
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
        let accent = crate::view::job_accent();
        card.linear_gradient(0.0, [(0.0, accent.alpha(0.22)), (1.0, accent.alpha(0.07))])
            .border(1.0, accent.alpha(0.30))
    } else {
        card
    };
    let card = interactive(
        card.role("button")
            .label(format!("{label} · {side} · {version}"))
            .focusable(true)
            .on_press(move |s: &mut State| s.open_project(open.clone(), side))
            .child(image(poster, (55.0, 82.0), "Poster"))
            .child(labels)
            .children(cleanup_available.then(|| library_menu_trigger(s, title))),
    );
    if cleanup_available {
        let folder = title.folder.clone();
        card.on_secondary_press(move |s: &mut State, point, _| {
            s.open_library_menu(folder.clone(), Some((point.x, point.y)));
        })
    } else {
        card
    }
}

fn library_menu_trigger(s: &State, title: &Title) -> El {
    let folder = title.folder.clone();
    let trigger_key = actions::library_menu_trigger_key(&folder);
    let menu_key = format!("{trigger_key}-menu");
    let open = s
        .actions
        .library_menu
        .as_ref()
        .is_some_and(|menu| menu.folder == folder);
    let press_folder = folder.clone();
    let close_folder = folder.clone();
    let trigger = IconButton::new(&icons::MORE_HORIZONTAL)
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .label("Title actions")
        .help("Title actions")
        .expanded(open)
        .on_press(move |s: &mut State| s.open_library_menu(press_folder.clone(), None))
        .build(kit())
        .key(trigger_key);
    Menu::new(menu_key)
        .label(format!("Actions for {}", title.name()))
        .trigger(trigger)
        .min_width(240.0)
        .open(open)
        .on_close(move |s: &mut State| s.close_library_menu(&close_folder))
        .build_trigger(kit())
}

fn library_actions_overlay(s: &State, layer: &mut Vec<El>) {
    let Some(open_menu) = &s.actions.library_menu else {
        return;
    };
    let Some(title) = s
        .shelf(Side::Local)
        .titles
        .value
        .as_ref()
        .and_then(|titles| titles.iter().find(|title| title.folder == open_menu.folder))
    else {
        return;
    };
    let folder = title.folder.clone();
    let trigger_key = actions::library_menu_trigger_key(&folder);
    let close_folder = folder.clone();
    let mut menu = Menu::new(format!("{trigger_key}-menu"))
        .label(format!("Actions for {}", title.name()))
        .open(true)
        .min_width(240.0)
        .on_close(move |s: &mut State| s.close_library_menu(&close_folder));
    if let Some((x, y)) = open_menu.point {
        menu = menu.at(x, y);
    }
    let open_title = title.clone();
    menu = menu.item(
        MenuItem::new("Open project")
            .key(format!("{trigger_key}-open"))
            .icon(&icons::FILM)
            .on_select(move |s: &mut State| {
                s.open_project(open_title.clone(), Side::Local);
            }),
    );
    if title.imdb().is_some() {
        let art_title = title.clone();
        menu = menu.item(
            MenuItem::new("Edit artwork")
                .key(format!("{trigger_key}-artwork"))
                .icon(&icons::LAYERS)
                .on_select(move |s: &mut State| {
                    s.open_project(art_title.clone(), Side::Local);
                    s.open_artwork("poster");
                }),
        );
    }
    let can_cleanup = actions::title_has_cleanup(title, s.kind)
        && !s.actions.busy
        && !s.offline
        && s.shelf_current(Side::Local)
        && s.actions.delete.is_none()
        && s.actions.cleanup.is_none()
        && s.active_title_job(title, s.kind).is_none();
    let cleanup_title = title.clone();
    menu.separator()
        .item(
            MenuItem::new("Remove empty local folders…")
                .key(format!("{trigger_key}-cleanup"))
                .icon(&icons::FOLDER)
                .danger(true)
                .disabled(!can_cleanup)
                .on_select(move |s: &mut State| {
                    s.begin_cleanup_title(&cleanup_title);
                }),
        )
        .build_overlay(kit(), layer);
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

pub fn search_field(
    key: &'static str,
    label: &'static str,
    field: &TextEdit,
    disabled: bool,
    on_edit: impl Fn(&mut State) -> &mut TextEdit + Clone + 'static,
) -> El {
    let clear_edit = on_edit.clone();
    let mut input = TextInput::new(field)
        .placeholder(label)
        .label(label)
        .leading_icon(&icons::SEARCH)
        .disabled(disabled)
        .on_edit(on_edit)
        .width(None);
    if !field.text.is_empty() {
        input = input
            .clear_button()
            .clear_button_label(format!("Clear {label}"))
            .on_action(move |s: &mut State, _| clear_edit(s).clear());
    }
    input.build(kit()).key(key)
}

pub fn text_field(
    key: &'static str,
    label: &'static str,
    field: &TextEdit,
    disabled: bool,
    on_edit: impl Fn(&mut State) -> &mut TextEdit + 'static,
) -> El {
    TextInput::new(field)
        .placeholder(label)
        .label(label)
        .disabled(disabled)
        .on_edit(on_edit)
        .width(None)
        .build(kit())
        .key(key)
}
