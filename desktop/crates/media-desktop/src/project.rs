use media_client::{FileCopy, Job, Kind, Quality, Side, Stream, Tag, TitleFile, Tree};
#[cfg(not(target_arch = "wasm32"))]
use rune::SurfaceFit;
use rune::tok::type_;
use rune::{Align, Color, El, ScrollSpec, Spring, Transition, col, el, row, text};
use rune_kit_core::{
    Badge, Button, ButtonVariant, Callout, Collapsible, ControlSize, IconButton, IconButtonVariant,
    Menu, MenuItem,
};

use crate::icons;
use crate::library::{image, tree_name};
#[cfg(not(target_arch = "wasm32"))]
use crate::player::Preview;
use crate::state::{Inspection, InspectorSection, Project, State, actions};
use crate::view::{
    body, button, glyph, heading, icon_text_button, interactive, job_ring, kit, load_status, muted,
    size, theme,
};
#[cfg(not(target_arch = "wasm32"))]
use crate::view::{icon_button, segmented_control, segmented_kit};

const INSPECTOR_WIDTH: f32 = 370.0;
const INSPECTOR_GAP: f32 = 14.0;

pub fn workspace(s: &State, project: &Project, compact: bool, layer: &mut Vec<El>) -> El {
    let active = s.active_inspection();
    if compact {
        return match active {
            Some(info) => file_info(s, info, &s.inspections, true, layer),
            None => page(s, project, true, layer),
        };
    }
    let mut inspector = row()
        .key("inspector-slot")
        .w(0.0)
        .min_w(0.0)
        .h_full()
        .shrink_by(0.0)
        .clip_x()
        .animated_width(
            if active.is_some() {
                INSPECTOR_WIDTH + INSPECTOR_GAP
            } else {
                0.0
            },
            Spring::new(0.23, 0.0),
        )
        .on_layout_tx(|s: &mut State, rect, tx| {
            if rect[2] <= INSPECTOR_GAP && s.closing_inspection.is_some() {
                s.closing_inspection = None;
            } else {
                tx.live_only();
            }
        });
    if let Some(info) = active.or(s.closing_inspection.as_ref()) {
        let tabs = if active.is_some() {
            &s.inspections
        } else {
            std::slice::from_ref(info)
        };
        let panel = file_info(s, info, tabs, false, layer);
        // The last tab stays visible during close but stops receiving input.
        let panel = if active.is_some() {
            panel
        } else {
            panel.inert()
        };
        inspector = inspector
            .child(el().w(INSPECTOR_GAP).shrink_by(0.0))
            .child(panel);
    }
    row()
        .key("project-workspace")
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .child(page(s, project, false, layer))
        .child(inspector)
}

fn page(s: &State, project: &Project, compact: bool, layer: &mut Vec<El>) -> El {
    let movie = s.movie(&project.title);
    let title = movie.map_or_else(|| project.title.name(), |movie| &movie.title);
    let metadata = movie.map(|movie| {
        [
            movie.year.as_deref(),
            movie.runtime.as_deref(),
            movie.genre.as_deref(),
        ]
        .into_iter()
        .flatten()
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
    });
    let overview = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(7.0)
        .child(muted(if s.kind == media_client::Kind::Movie {
            "Movie workspace"
        } else {
            "TV workspace"
        }))
        .child(heading(title))
        .children(metadata.filter(|value| !value.is_empty()).map(muted))
        .children(
            movie
                .and_then(|movie| movie.director.as_deref())
                .filter(|value| !value.is_empty())
                .map(muted),
        )
        .children(project.title.imdb().map(muted));
    let poster = project
        .poster
        .as_ref()
        .or_else(|| s.shelf(project.side).posters.get(&project.title.folder));
    let artwork = col()
        .max_w_frac(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(body("Artwork"))
        .child(
            row()
                .gap(10.0)
                .flex_wrap()
                .child(
                    col()
                        .gap(4.0)
                        .child(
                            interactive(image(poster, (78.0, 117.0), "Poster"))
                                .key("edit-poster")
                                .role("button")
                                .label("Choose poster artwork")
                                .focusable(true)
                                .on_press(|s: &mut State| s.open_artwork("poster"))
                                .disabled(s.offline),
                        )
                        .child(muted("Poster")),
                )
                .child(
                    col()
                        .gap(4.0)
                        .child(
                            interactive(image(project.thumb.as_ref(), (208.0, 117.0), "Thumb"))
                                .key("edit-thumb")
                                .role("button")
                                .label("Choose thumbnail artwork")
                                .focusable(true)
                                .on_press(|s: &mut State| s.open_artwork("thumb"))
                                .disabled(s.offline),
                        )
                        .child(muted("Thumb")),
                ),
        );
    let hero = if compact { col() } else { row() }
        .w_full()
        .flex_wrap()
        .padding(16.0)
        .gap(16.0)
        .radius(10.0)
        .fill(theme().control_track)
        .child(overview)
        .child(artwork);
    let mut scroll = col()
        .key("project-scroll")
        .grow(1.0)
        .min_h(0.0)
        .gap(12.0)
        .scroll(ScrollSpec::default());
    if compact {
        scroll = scroll.child(crate::view::mobile_header(s));
    }
    scroll = scroll
        .child(
            row().gap(8.0).flex_wrap().child(
                Button::new("Back to Library")
                    .variant(ButtonVariant::Ghost)
                    .icon(&icons::ARROW_LEFT)
                    .on_press(State::close_project)
                    .build(kit())
                    .key("back-library"),
            ),
        )
        .child(hero);
    if let Some(banner) = cleanup_banner(s, project) {
        scroll = scroll.child(banner);
    }
    col()
        .key("project-main")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(10.0)
        .child(scroll.child(files(s, project, compact, layer)))
}

fn cleanup_banner(s: &State, project: &Project) -> Option<El> {
    let targets = actions::project_cleanup_targets(s);
    if targets.is_empty() || s.active_title_job(&project.title, s.kind).is_some() {
        return None;
    }
    let raw = targets.iter().any(|target| target.tree == Tree::Raw);
    let compressed = targets.iter().any(|target| target.tree == Tree::Compressed);
    let title = if targets.len() == 1 {
        "Empty local folder"
    } else {
        "Empty local folders"
    };
    let description = match (raw, compressed) {
        (true, true) => "Raw and Compressed folders are empty.".to_owned(),
        (true, false) => "The Raw folder is empty.".to_owned(),
        (false, true) => "The Compressed folder is empty.".to_owned(),
        _ => return None,
    };
    Some(
        Callout::neutral()
            .icon(&icons::FOLDER)
            .title(title)
            .description(description)
            .trailing(
                Button::new("Clean up")
                    .variant(ButtonVariant::Outline)
                    .icon(&icons::FOLDER)
                    .disabled(s.actions.busy || s.offline)
                    .on_press(State::begin_cleanup_project)
                    .build(kit())
                    .key("cleanup-folders"),
            )
            .build(kit())
            .key("empty-folders-callout"),
    )
}

fn file_paths(s: &State, file: &TitleFile) -> Option<(String, String, String)> {
    let detail = s.detail.value.as_ref()?;
    let inventory = detail
        .inventories
        .iter()
        .find(|inv| inv.tree == file.tree)?;
    let tree = match file.tree {
        Tree::Raw => "raw",
        Tree::Compressed => "compressed",
    };
    let kind = match s.kind {
        Kind::Movie => "movie",
        Kind::Tv => "tv",
    };
    let local_root = format!("{tree}/{kind}/{}", inventory.local_folder);
    let local_path = format!("{local_root}/{}", file.name);
    let remote_name = file
        .remote
        .as_ref()
        .map(|copy| {
            if copy.name.is_empty() {
                file.name.as_str()
            } else {
                copy.name.as_str()
            }
        })
        .unwrap_or(file.name.as_str());
    let remote_path = format!("{tree}/{kind}/{}/{remote_name}", inventory.remote_folder);
    Some((local_root, local_path, remote_path))
}

pub(crate) fn file_jobs<'a>(s: &'a State, file: &TitleFile, side: Side) -> Vec<&'a Job> {
    let Some((local_root, local_path, remote_path)) = file_paths(s, file) else {
        return Vec::new();
    };
    s.jobs
        .value
        .iter()
        .flat_map(|page| &page.jobs)
        .filter(|job| {
            !job.finished
                && job_location(job, file, &local_root, &local_path, &remote_path) == Some(side)
        })
        .collect()
}

fn job_location(
    job: &Job,
    file: &TitleFile,
    local_root: &str,
    local_path: &str,
    remote_path: &str,
) -> Option<Side> {
    let media = job.media.as_ref()?;
    match media.kind.as_deref() {
        Some("transfer") => {
            let remote_tail = format!("/{remote_path}");
            let local_browse = media.browse_path.as_deref().is_some_and(|path| {
                path == local_root || path.starts_with(&format!("{local_root}/"))
            });
            let matches = media
                .output
                .as_deref()
                .is_some_and(|output| output.ends_with(&remote_tail))
                || (media.input.as_deref() == Some(file.name.as_str()) && local_browse);
            matches.then_some(Side::Local)
        }
        Some("download") => {
            let remote_tail = format!("/{remote_path}");
            let matches = media.output.as_deref() == Some(local_path)
                || media
                    .input
                    .as_deref()
                    .is_some_and(|input| input.ends_with(&remote_tail));
            matches.then_some(Side::Remote)
        }
        Some("vmaf") => (file.tree == Tree::Compressed
            && (media.output.as_deref() == Some(local_path)
                || media.output.as_deref() == Some(remote_path)))
        .then_some(Side::Local),
        _ => (file.tree == Tree::Raw && media.input.as_deref() == Some(local_path))
            .then_some(Side::Local),
    }
}

fn files(s: &State, project: &Project, compact: bool, layer: &mut Vec<El>) -> El {
    let checking = !s.detail.stale
        && s.detail.value.as_ref().is_some_and(|detail| {
            detail
                .inventories
                .iter()
                .any(|inventory| inventory.checking_copies)
        });
    let partial = s.detail.value.as_ref().is_some_and(|detail| {
        detail
            .inventories
            .iter()
            .any(|inventory| inventory.local_error.is_some() || inventory.remote_error.is_some())
    });
    let freshness = if s.detail.pending && s.detail.value.is_some() {
        Some("Refreshing…".to_owned())
    } else if let Some(observed) = s.detail.observed {
        let seconds = observed.elapsed().as_secs();
        let age = match seconds {
            0..=59 => "just now".to_owned(),
            60..=3599 => format!("{}m ago", seconds / 60),
            _ => format!("{}h ago", seconds / 3600),
        };
        let label = if s.detail.stale || partial {
            "Last full comparison"
        } else {
            "Updated"
        };
        Some(format!("{label} {age}"))
    } else {
        None
    };
    col()
        .key("files")
        .w_full()
        .gap(10.0)
        .child(
            row()
                .items_center()
                .gap(8.0)
                .flex_wrap()
                .child(heading("Files"))
                .child(el().grow(1.0))
                .children(freshness.map(muted))
                .child(
                    Button::new(if s.detail.error.is_some() || partial {
                        "Retry"
                    } else {
                        "Refresh"
                    })
                    .variant(ButtonVariant::Outline)
                    .icon(&icons::REFRESH)
                    .disabled(s.offline || s.detail.pending)
                    .on_press(State::retry_detail)
                    .build(kit())
                    .key("recheck-files"),
                ),
        )
        .children(load_status(&s.detail, "file comparison").map(|status| status.key("file-status")))
        .children(checking.then(|| muted("Verifying matching copies…")))
        .child(file_section(s, Tree::Raw, project.raw_open, compact, layer))
        .child(file_section(
            s,
            Tree::Compressed,
            project.compressed_open,
            compact,
            layer,
        ))
}

fn file_section(s: &State, tree: Tree, open: bool, compact: bool, layer: &mut Vec<El>) -> El {
    let section_key = format!("files-{}", tree.wire());
    let section = Collapsible::new(tree_name(tree), open)
        .key(section_key.clone())
        .ghost()
        .arrow_start()
        .arrow_always()
        .on_toggle(move |s: &mut State| {
            if let Some(project) = &mut s.project {
                let expanded = match tree {
                    Tree::Raw => &mut project.raw_open,
                    Tree::Compressed => &mut project.compressed_open,
                };
                *expanded = !*expanded;
            }
        });
    if !open {
        return section
            .build(kit())
            .padding(14.0)
            .radius(10.0)
            .fill(theme().control_track);
    }
    let inventory = s
        .detail
        .value
        .as_ref()
        .and_then(|detail| detail.inventories.iter().find(|inv| inv.tree == tree));
    let local_error = inventory.and_then(|inv| inv.local_error.as_deref());
    let remote_error = inventory.and_then(|inv| inv.remote_error.as_deref());
    let mut files: Vec<_> = s
        .detail
        .value
        .iter()
        .flat_map(|detail| &detail.files)
        .filter(|file| file.tree == tree)
        .collect();
    files.sort_by_cached_key(|file| (file_label(s, file).to_lowercase(), file.name.to_lowercase()));
    let mut content = col().key(format!("files-{}-body", tree.wire())).gap(9.0);
    for (side, error) in [(Side::Local, local_error), (Side::Remote, remote_error)] {
        if let Some(error) = error {
            content = content.child(
                text(format!("{side}: {error}"))
                    .key(format!("inventory-error-{side}"))
                    .color(theme().text_secondary)
                    .wrap(),
            );
        }
    }
    if files.is_empty()
        && s.detail.value.is_some()
        && !s.detail.stale
        && local_error.is_none()
        && remote_error.is_none()
    {
        content = content.child(muted("No files.").key("empty"));
    }
    section
        .child(content.children(files.into_iter().map(|file| {
            file_row(
                s,
                file,
                local_error.is_some() || s.detail.stale,
                remote_error.is_some() || s.detail.stale,
                compact,
                layer,
            )
        })))
        .build(kit())
        .padding(14.0)
        .radius(10.0)
        .fill(theme().control_track)
}

fn file_tag(file: &TitleFile) -> Option<&Tag> {
    file.local
        .as_ref()
        .and_then(|copy| copy.tag.as_ref())
        .or_else(|| file.remote.as_ref().and_then(|copy| copy.tag.as_ref()))
}

pub(crate) fn file_label(s: &State, file: &TitleFile) -> String {
    let own = file_tag(file);
    let source = file
        .source
        .as_ref()
        .and_then(|source| source.file_id.as_deref())
        .and_then(|id| {
            s.detail
                .value
                .as_ref()?
                .files
                .iter()
                .find(|raw| raw.id == id)
        })
        .and_then(file_tag);
    let tag = if own.is_none_or(|tag| tag.role == "video") {
        source.filter(|tag| tag.role == "episode").or(own)
    } else {
        own
    };
    let label = tag
        .filter(|tag| !tag.label.is_empty())
        .map_or(file.name.as_str(), |tag| &tag.label);
    own.and_then(|tag| tag.version.as_deref())
        .filter(|version| !version.is_empty())
        .map_or_else(
            || label.to_owned(),
            |version| format!("{label} · {version}"),
        )
}

fn file_row(
    s: &State,
    file: &TitleFile,
    local_error: bool,
    remote_error: bool,
    compact: bool,
    layer: &mut Vec<El>,
) -> El {
    let label = file_label(s, file);
    let mut row_header = row().gap(6.0).items_center().child(body(&label).grow(1.0));
    if !s.detail.stale
        && let Some(copy) = &file.check
    {
        if copy.verified {
            row_header = row_header.child(muted("Verified copy"));
        } else if copy.checking {
            row_header = row_header.child(muted("Checking copy…"));
        }
    }
    let direction = s
        .detail
        .value
        .as_ref()
        .and_then(|detail| {
            detail
                .inventories
                .iter()
                .find(|inventory| inventory.tree == file.tree)
        })
        .and_then(|inventory| actions::transfer_side(s, file, inventory))
        .filter(|_| {
            s.detail.error.is_none()
                && [Side::Local, Side::Remote]
                    .into_iter()
                    .all(|side| file_jobs(s, file, side).is_empty())
        });
    let arrow = direction.map(|side| {
        let id = file.id.clone();
        let key = format!("transfer-{id}");
        let (label, icon) = if side == Side::Local {
            ("Upload to Jellyfin", &icons::ARROW_RIGHT)
        } else {
            ("Download from Jellyfin", &icons::ARROW_LEFT)
        };
        IconButton::new(icon)
            .variant(IconButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .label(label)
            .help(label)
            .disabled(s.offline)
            .on_press(move |s: &mut State| s.begin_transfer(&id))
            .build(kit())
            .key(key)
    });
    col()
        .key(file.id.clone())
        .w_full()
        .gap(6.0)
        .py(8.0)
        .child(row_header)
        .child(
            (if compact { col() } else { row() })
                .gap(10.0)
                .child(location(s, file, &label, Side::Local, local_error, layer))
                .children(if compact && arrow.is_none() {
                    None
                } else {
                    Some(
                        if compact {
                            row().w_full()
                        } else {
                            col().w(32.0)
                        }
                        .shrink_by(0.0)
                        .center()
                        .children(arrow),
                    )
                })
                .child(location(s, file, &label, Side::Remote, remote_error, layer)),
        )
}

fn location(
    s: &State,
    file: &TitleFile,
    label: &str,
    side: Side,
    unavailable: bool,
    layer: &mut Vec<El>,
) -> El {
    let (copy, side_icon, fill, border, ink) = match side {
        Side::Local => (&file.local, &icons::LOCAL, 0x172b43, 0x2b4a69, 0x95bfff),
        Side::Remote => (&file.remote, &icons::REMOTE, 0x142f2b, 0x28514a, 0x8acabb),
    };
    let fill = Color::srgb(fill);
    let border = Color::srgb(border);
    let ink = Color::srgb(ink);
    let info_key = match side {
        Side::Local => "info-local",
        Side::Remote => "info-remote",
    };
    let copy_action = copy
        .as_ref()
        .map(|copy| (copy.clone(), label.to_owned(), file.id.clone()));
    let mut job_col = None;
    let body_col = if let Some(copy) = copy.as_ref() {
        let jobs = file_jobs(s, file, side);
        let active_job = jobs.iter().copied().find(|job| job.status != "queued");
        let queued = jobs.iter().filter(|job| job.status == "queued").count();
        let mut header = row()
            .min_h(20.0)
            .items_center()
            .gap(6.0)
            .child(glyph(side_icon, 15.0, ink))
            .child(body(side.to_string()));
        if queued > 0 {
            header = header.child(interactive(
                crate::view::queued_badge(format!("{queued} queued"))
                    .key(format!("queued-{side}-{}", file.id))
                    .role("button")
                    .label(format!("{queued} queued · Open queue"))
                    .focusable(true)
                    .on_press(|s: &mut State| s.open_queue()),
            ));
        }
        let actions_menu = copy_actions_menu(s, file, side, actions::CopyMenuOrigin::Card, layer);
        header = header.child(el().key("copy-header-spacer").grow(1.0));
        if let Some(job) = active_job {
            job_col = Some(
                col()
                    .key("copy-active-job")
                    .items_center()
                    .gap(2.0)
                    .pr(10.0)
                    .child(actions_menu)
                    .child(job_ring(s, job, 28.0))
                    .child(muted(task_word(job))),
            );
        } else {
            header = header.child(actions_menu);
        }
        let mut facts = row()
            .key("copy-facts")
            .min_h(16.0)
            .gap(6.0)
            .items_center()
            .child(muted(size(copy.bytes)).shrink_by(0.0));
        if let Some(score) = primary_vmaf(copy) {
            facts = facts.child(vmaf_badge(score).key("copy-vmaf"));
            let extra = copy.vmaf.len().saturating_sub(1);
            if extra > 0 {
                facts = facts.child(muted(format!("+{extra} tests")).key("copy-extra-tests"));
            }
        }
        col()
            .grow(1.0)
            .min_w(0.0)
            .padding(10.0)
            .gap(4.0)
            .child(header)
            .child(muted(if copy.name.is_empty() {
                &file.name
            } else {
                &copy.name
            }))
            .child(facts)
    } else {
        col()
            .grow(1.0)
            .min_w(0.0)
            .padding(10.0)
            .gap(4.0)
            .child(
                row()
                    .min_h(20.0)
                    .gap(6.0)
                    .items_center()
                    .child(glyph(side_icon, 15.0, ink))
                    .child(body(side.to_string())),
            )
            .child(muted(if unavailable {
                "Unavailable"
            } else {
                "No copy"
            }))
            .child(row().min_h(16.0))
    };
    let mut card = row()
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .radius(7.0)
        .fill(fill)
        .border(1.0, border)
        .child(body_col);
    if let Some(job_col) = job_col {
        card = card.child(job_col);
    }
    let Some((copy_target, title, menu_file)) = copy_action else {
        return card.key(info_key);
    };
    interactive(
        card.key(info_key)
            .role("button")
            .label(format!("Open file information · {side} · {label}"))
            .focusable(true)
            .on_press(move |s: &mut State| s.inspect(title.clone(), side, copy_target.clone()))
            .on_secondary_press(move |s: &mut State, point, _| {
                s.open_copy_menu(
                    &menu_file,
                    side,
                    actions::CopyMenuOrigin::Card,
                    Some((point.x, point.y)),
                );
            }),
    )
}

fn copy_actions_menu(
    s: &State,
    file: &TitleFile,
    side: Side,
    origin: actions::CopyMenuOrigin,
    layer: &mut Vec<El>,
) -> El {
    let trigger_key = actions::copy_actions_trigger_key(&file.id, side, origin);
    let menu_key = format!("{trigger_key}-menu");
    let menu_state = s
        .actions
        .copy_menu
        .as_ref()
        .filter(|menu| menu.file_id == file.id && menu.side == side && menu.origin == origin);
    let open = menu_state.is_some();
    let point = menu_state.and_then(|menu| menu.point);
    let press_id = file.id.clone();
    let trigger = IconButton::new(&icons::MORE_HORIZONTAL)
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .label("File actions")
        .help("File actions")
        .expanded(open)
        .on_press(move |s: &mut State| {
            s.open_copy_menu(&press_id, side, origin, None);
        })
        .build(kit())
        .key(trigger_key.clone());
    let inventory = s
        .detail
        .value
        .as_ref()
        .and_then(|detail| detail.inventories.iter().find(|inv| inv.tree == file.tree));
    let direction = inventory.and_then(|inventory| actions::transfer_side(s, file, inventory));
    let busy = s.actions.busy;
    let jobs = [Side::Local, Side::Remote]
        .into_iter()
        .any(|job_side| !file_jobs(s, file, job_side).is_empty());
    let can_act = !busy && !s.offline && !jobs && !s.detail.stale && s.detail.error.is_none();
    let label = file_label(s, file);
    let close_id = file.id.clone();
    let mut menu = Menu::new(menu_key)
        .label(format!("Actions for {label}"))
        .trigger(trigger)
        .min_width(220.0)
        .open(open)
        .on_close(move |s: &mut State| s.close_copy_menu(&close_id, side, origin));
    if let Some((x, y)) = point {
        menu = menu.at(x, y);
    }
    let info_id = file.id.clone();
    menu = menu.item(
        MenuItem::new("File information")
            .key(format!("{trigger_key}-info"))
            .icon(&icons::DOCUMENT)
            .on_select(move |s: &mut State| s.inspect_copy(&info_id, side)),
    );
    if can_act && let Some(direction) = direction {
        let transfer_id = file.id.clone();
        let (label, icon) = if direction == Side::Local {
            ("Upload to Jellyfin", &icons::ARROW_RIGHT)
        } else {
            ("Download to local", &icons::ARROW_LEFT)
        };
        menu = menu.item(
            MenuItem::new(label)
                .key(format!("{trigger_key}-transfer"))
                .icon(icon)
                .on_select(move |s: &mut State| s.begin_transfer(&transfer_id)),
        );
    }
    let delete_id = file.id.clone();
    menu.separator()
        .item(
            MenuItem::new(if side == Side::Local {
                "Delete local file…"
            } else {
                "Delete from Jellyfin…"
            })
            .key(format!("{trigger_key}-delete"))
            .icon(&icons::TRASH)
            .danger(true)
            .disabled(!can_act)
            .on_select(move |s: &mut State| s.begin_delete(&delete_id, side)),
        )
        .build(kit(), layer)
}

fn task_word(job: &Job) -> &'static str {
    match job.transfer_phase.as_deref() {
        Some("verifying") => return "verify",
        Some("publishing") => return "publish",
        Some("checking") => return "check",
        _ => {}
    }
    match job.media.as_ref().and_then(|media| media.kind.as_deref()) {
        Some("download") => "download",
        Some("transfer") => "upload",
        Some("vmaf") => "vmaf",
        _ if job
            .media
            .as_ref()
            .and_then(|media| media.input.as_deref())
            .is_some() =>
        {
            "compress"
        }
        _ => "task",
    }
}

fn file_info(
    s: &State,
    info: &Inspection,
    tabs: &[Inspection],
    compact: bool,
    layer: &mut Vec<El>,
) -> El {
    let tree = if info.copy.path.starts_with("raw/") {
        Tree::Raw
    } else {
        Tree::Compressed
    };
    let filename = info.copy.path.rsplit('/').next().unwrap_or(&info.copy.path);
    let title_file = s.detail.value.as_ref().and_then(|detail| {
        detail.files.iter().find(|file| {
            let copy = match info.side {
                Side::Local => &file.local,
                Side::Remote => &file.remote,
            };
            copy.as_ref()
                .is_some_and(|copy| copy.path == info.copy.path)
        })
    });
    let details = info.details.value.as_ref();
    let probe = details.and_then(|details| details.probe.as_ref());
    let format = probe.and_then(|probe| probe.format.as_ref());
    let duration = format.and_then(|format| positive(format.duration.as_deref()));
    let video = probe.and_then(|probe| {
        probe
            .streams
            .iter()
            .find(|stream| stream.codec_type == "video")
    });
    let mut badges = row()
        .gap(6.0)
        .flex_wrap()
        .child(inspector_badge(info.side.to_string()))
        .child(inspector_badge(tree_name(tree)));
    if let Some(video) = video {
        badges = badges.child(inspector_badge(codec(video)).key("video-codec"));
    }
    let active = s
        .active_inspection()
        .is_some_and(|active| active.key == info.key);
    let actions_menu = if active && let Some(file) = title_file {
        Some(copy_actions_menu(
            s,
            file,
            info.side,
            actions::CopyMenuOrigin::Inspector,
            layer,
        ))
    } else {
        None
    };
    let mut title_row = row()
        .key("inspection-title-row")
        .w_full()
        .gap(8.0)
        .items_center()
        .child(
            text(&info.label)
                .font(type_::TITLE)
                .color(theme().text)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );
    if let Some(actions_menu) = actions_menu {
        title_row = title_row.child(actions_menu);
    }
    let mut content = col()
        .key(format!("file-info-scroll-{}", info.key))
        .transition(Transition::none())
        .grow(1.0)
        .min_h(0.0)
        .px(16.0)
        .py(12.0)
        .scroll(ScrollSpec::default())
        .child(
            col()
                .gap(6.0)
                .pb(14.0)
                .child(title_row)
                .child(
                    text(filename)
                        .font(type_::BODY)
                        .color(theme().text_secondary)
                        .wrap(),
                )
                .child(badges),
        );
    let mut summary = col().child(numeric_property("Size", size(info.copy.bytes)));
    let jobs = title_file
        .filter(|_| info.side == Side::Local)
        .map_or_else(Vec::new, |file| file_jobs(s, file, Side::Local));
    if info.side == Side::Local
        && info.copy.is_video()
        && !info.copy.read_only
        && jobs.is_empty()
        && info.copy.tag.as_ref().is_none_or(|tag| tag.role != "title")
    {
        let editing = s
            .actions
            .edit
            .as_ref()
            .is_some_and(|edit| edit.file.path == info.copy.path);
        summary = summary.child(if editing {
            actions::tag_editor(s)
        } else {
            actions::tag_control(s, &info.copy)
        });
    }
    if let Some(source) = title_file.and_then(|file| file.source.as_ref()) {
        if let Some(path) = &source.path {
            summary = summary.child(property(
                "Raw source",
                format!("{} ({})", basename(path), source.kind),
            ));
        } else if source.kind == "none" {
            summary = summary.child(property("Raw source", "Not linked"));
        }
    }
    if info.copy.modified != 0
        && let Ok(date) = time::OffsetDateTime::from_unix_timestamp(info.copy.modified / 1000)
    {
        summary = summary.child(property(
            "Modified",
            date.format(time::macros::format_description!(
                "[year]-[month]-[day] [hour]:[minute]:[second] UTC"
            ))
            .unwrap_or_default(),
        ));
    }
    if let Some(probe) = probe {
        if let Some(resolution) = video.and_then(resolution) {
            summary = summary.child(numeric_property("Resolution", resolution));
        }
        if let Some(format) = format {
            if let Some(duration) = duration {
                summary = summary.child(numeric_property("Duration", vmaf_clock(duration.floor())));
            }
            if let Some(rate) = bitrate(format.bit_rate.as_deref()) {
                summary = summary.child(numeric_property("Overall bitrate", rate));
            }
            if let Some(name) = &format.format_name {
                summary = summary.child(property("Container", name));
            }
        }
        if let Some(video) = video {
            summary = summary.child(property("Video", codec(video)));
        }
        for (index, track) in probe
            .streams
            .iter()
            .filter(|stream| stream.codec_type == "audio")
            .take(2)
            .enumerate()
        {
            summary = summary.child(property(
                format!("Audio {}", index + 1),
                stream_summary(track),
            ));
        }
    }
    let file_size = size(info.copy.bytes);
    let summary_hint = duration.map_or_else(
        || file_size.clone(),
        |duration| format!("{file_size} · {}", vmaf_clock(duration.floor())),
    );
    content = content.child(inspector_section(
        info,
        InspectorSection::Summary,
        muted(summary_hint),
        summary,
    ));
    if !info.copy.vmaf.is_empty()
        || (info.side == Side::Local && tree == Tree::Compressed && info.copy.is_video())
    {
        let hint = primary_vmaf(&info.copy).map_or_else(
            || muted("Not tested"),
            |test| {
                text(format!("{:.1}", test.score))
                    .font(type_::LABEL.mono())
                    .color(vmaf_tier(test.score).1)
            },
        );
        let mut panel = if info.copy.vmaf.is_empty() {
            col().gap(8.0)
        } else {
            vmaf_section(&info.copy.vmaf)
        };
        if info.side == Side::Local
            && tree == Tree::Compressed
            && info.copy.is_video()
            && !info.copy.read_only
        {
            let incompatible = details
                .and_then(|details| details.encoding.as_ref())
                .is_some_and(|encoding| {
                    encoding["Source"] == "dvd"
                        || encoding["DetectCrop"] == true
                        || encoding["Deinterlace"] == "ivtc"
                });
            if incompatible {
                panel = panel.child(
                    muted("VMAF requires an uncropped Blu-ray encode with matching cadence.")
                        .key("vmaf-incompatible"),
                );
            } else if let Some(job) = jobs.iter().find(|job| task_word(job) == "vmaf") {
                panel = panel.child(
                    button(
                        "vmaf-progress",
                        crate::library::job_text(job),
                        false,
                        State::open_queue,
                    )
                    .w_fit(),
                );
            } else if !jobs.is_empty() {
                panel = panel.child(
                    muted("Wait for this file’s active job to finish before testing.")
                        .key("vmaf-file-busy"),
                );
            } else {
                let copy = info.copy.clone();
                panel = panel.child(
                    Button::new("Test…")
                        .variant(ButtonVariant::Neutral)
                        .disabled(s.offline || !s.comparison_current(&[Side::Local]))
                        .on_press(move |s: &mut State| s.begin_vmaf(copy.clone()))
                        .build(kit())
                        .key("start-vmaf")
                        .w_fit(),
                );
            }
        }
        content = content.child(inspector_section(info, InspectorSection::Vmaf, hint, panel));
    }
    if info.copy.is_video() {
        #[cfg(not(target_arch = "wasm32"))]
        if tree == Tree::Compressed {
            content = content.child(inspector_section(
                info,
                InspectorSection::Sample,
                muted(format!("{}% start", s.position)),
                sample_controls(s, info),
            ));
        }
        let mut streams = col().gap(8.0).children(
            load_status(&info.details, "file information").map(|status| status.key("probe-status")),
        );
        let probe_error = details.and_then(|details| details.probe_error.as_deref());
        if let Some(error) = probe_error {
            streams = streams.child(text(error).key("probe-error").color(theme().text).wrap());
        }
        if let Some(probe) = probe {
            for stream in &probe.streams {
                streams = streams.child(
                    col()
                        .key(format!("stream-{}", stream.index))
                        .gap(3.0)
                        .child(inspector_rule())
                        .child(
                            row()
                                .pt(4.0)
                                .items_center()
                                .gap(8.0)
                                .child(body(&stream.codec_type).grow(1.0))
                                .child(body(codec(stream)))
                                .child(muted(format!("#{}", stream.index))),
                        )
                        .child(
                            text(stream_summary(stream))
                                .color(theme().text_secondary)
                                .wrap(),
                        ),
                );
            }
        }
        if !info.details.pending {
            streams = streams.child(row().key("probe-controls").child(icon_text_button(
                "probe",
                if info.side == Side::Remote {
                    "Run ffprobe on server"
                } else {
                    "Run ffprobe"
                },
                &icons::ACTIVITY,
                false,
                |s| s.reload_active_inspection(true),
            )));
        }
        let stream_hint = if info.details.error.is_some() || probe_error.is_some() {
            "Probe failed".into()
        } else if info.details.pending {
            "Loading…".into()
        } else {
            probe.map_or_else(
                || "Not probed".into(),
                |probe| format!("{} streams", probe.streams.len()),
            )
        };
        content = content.child(inspector_section(
            info,
            InspectorSection::Streams,
            muted(stream_hint),
            streams,
        ));
        if let Some(encoding) = details
            .and_then(|details| details.encoding.as_ref())
            .and_then(|encoding| encoding.as_object())
            .filter(|encoding| encoding.values().any(|value| !value.is_null()))
        {
            let hint = encoding
                .get("CRF")
                .and_then(|value| value.as_i64())
                .map(|crf| format!("CRF {crf}"))
                .or_else(|| {
                    encoding
                        .get("RateControl")
                        .and_then(|value| value.as_str())
                        .map(str::to_owned)
                })
                .unwrap_or_default();
            content = content.child(inspector_section(
                info,
                InspectorSection::Compression,
                muted(hint),
                col().children(encoding.iter().filter(|(_, value)| !value.is_null()).map(
                    |(key, value)| {
                        property(
                            key,
                            value
                                .as_str()
                                .map_or_else(|| value.to_string(), str::to_owned),
                        )
                    },
                )),
            ));
        }
    }
    let panel = if compact {
        col().w_full()
    } else {
        col().w(INSPECTOR_WIDTH)
    }
    .key("file-info")
    .transition(Transition::none())
    .role("region")
    .label("File information")
    .shrink_by(0.0)
    .h_full()
    .min_h(0.0)
    .children(compact.then(|| {
        button(
            "back-project",
            "Back to files",
            false,
            State::close_inspections,
        )
    }))
    .child({
        let width = if tabs.len() == 1 { 300.0 } else { 178.0 };
        row()
            .key("inspection-tabs")
            .role("tablist")
            .label("Inspected files")
            .w_full()
            .gap(4.0)
            .corners([8.0, 8.0, 0.0, 0.0])
            .fill(theme().bg)
            .scroll_x()
            .children(
                tabs.iter()
                    .map(|tab| inspection_tab(tab, width, tab.key == info.key)),
            )
    })
    .child(
        col()
            .key("inspection-body")
            .role("tabpanel")
            .label(format!("{} · {}", info.side, info.label))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .corners([0.0, 0.0, 10.0, 10.0])
            .fill(theme().control_track)
            .child(content),
    );
    if active && let Some(file) = title_file {
        let file_id = file.id.clone();
        let side = info.side;
        panel.on_secondary_press(move |s: &mut State, point, _| {
            s.open_copy_menu(
                &file_id,
                side,
                actions::CopyMenuOrigin::Inspector,
                Some((point.x, point.y)),
            );
        })
    } else {
        panel
    }
}

fn inspector_rule() -> El {
    el().w_full()
        .h(1.0)
        .fill(Color::WHITE.alpha(0.09))
        .a11y_hidden()
}

fn inspector_badge(label: impl Into<String>) -> El {
    el().px(7.0)
        .py(3.0)
        .radius(5.0)
        .fill(Color::WHITE.alpha(0.06))
        .child(muted(label))
}

fn inspector_section(info: &Inspection, section: InspectorSection, hint: El, content: El) -> El {
    use InspectorSection::*;
    let (key, label, icon) = match section {
        Summary => ("summary", "Summary", &icons::DOCUMENT),
        Vmaf => ("vmaf", "VMAF", &icons::ACTIVITY),
        #[cfg(not(target_arch = "wasm32"))]
        Sample => ("sample", "Sample Video", &icons::PLAY),
        Streams => ("streams", "Stream Details", &icons::LAYERS),
        Compression => ("compression", "Compression Settings", &icons::SLIDERS),
    };
    let open = info.section_open(section);
    col().key(key).shrink_by(0.0).child(inspector_rule()).child(
        Collapsible::new(label, open)
            .key(format!("inspector-{key}"))
            .ghost()
            .arrow_start()
            .arrow_always()
            .leading(glyph(icon, 15.0, theme().text_secondary).a11y_hidden())
            .trailing(hint)
            .on_toggle(move |s: &mut State| s.toggle_inspection_section(section))
            .child(col().pb(12.0).child(content))
            .build(kit()),
    )
}

fn inspection_tab(tab: &Inspection, width: f32, selected: bool) -> El {
    let key = tab.key.clone();
    let close_key = tab.key.clone();
    let side = match tab.side {
        Side::Local => "Local",
        Side::Remote => "Jellyfin",
    };
    let label = format!("{side} · {}", tab.label);
    let tab_id = format!("inspect-tab-{side}-{}", tab.copy.path);
    let close_id = format!("inspect-close-{side}-{}", tab.copy.path);
    row()
        .key(format!("inspection-{}", tab.key))
        .transition(Transition::none())
        .w(width)
        .shrink_by(0.0)
        .gap(2.0)
        .items_center()
        .corners([8.0, 8.0, 0.0, 0.0])
        .fill(if selected {
            theme().control_track
        } else {
            Color::BLACK.alpha(0.28)
        })
        .child(interactive(
            el().key(tab_id)
                .role("tab")
                .label(label.clone())
                .controls("inspection-body")
                .a11y_selected(selected)
                .focusable(true)
                .grow(1.0)
                .min_w(0.0)
                .px(8.0)
                .h(36.0)
                .items_center()
                .on_press(move |s: &mut State| s.select_inspection(key.clone()))
                .child(body(label)),
        ))
        .child(
            IconButton::new(&icons::CLOSE)
                .variant(IconButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .label(format!("Close {side} · {}", tab.label))
                .help(format!("Close {side} · {}", tab.label))
                .on_press(move |s: &mut State| s.close_inspection(&close_key))
                .build(kit())
                .key(close_id),
        )
}

fn primary_vmaf(copy: &FileCopy) -> Option<&Quality> {
    copy.vmaf
        .iter()
        .filter(|test| test.full)
        .max_by_key(|test| test.tested)
        .or_else(|| copy.vmaf.iter().max_by_key(|test| test.tested))
}

fn vmaf_tier(score: f64) -> (&'static str, Color) {
    if score >= 95.0 {
        ("Excellent", rune::oklch(0.78, 0.13, 152.0))
    } else if score >= 90.0 {
        ("Good", rune::oklch(0.76, 0.14, 250.0))
    } else if score >= 80.0 {
        ("Fair", rune::oklch(0.78, 0.12, 75.0))
    } else {
        ("Low", rune::oklch(0.68, 0.16, 25.0))
    }
}

fn vmaf_badge(test: &Quality) -> El {
    let (_, color) = vmaf_tier(test.score);
    let mode = if test.full { "Full" } else { "Sample" };
    Badge::new(format!("VMAF {:.1} · {mode}", test.score))
        .colors(color.alpha(0.16), color, Some(color.alpha(0.38)))
        .truncate()
        .build(crate::view::kit())
}

fn vmaf_clock(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}",
        total / 3600,
        total / 60 % 60,
        total % 60
    )
}

fn fps_text(rate: &str) -> Option<String> {
    let fps = if let Some((numerator, denominator)) = rate.split_once('/') {
        let num: f64 = numerator.parse().ok()?;
        let den: f64 = denominator.parse().ok()?;
        if den == 0.0 {
            return None;
        }
        num / den
    } else {
        rate.parse().ok()?
    };
    (fps.is_finite() && fps > 0.0).then(|| format!("{fps:.3} fps"))
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn vmaf_section(tests: &[Quality]) -> El {
    let mut section = col().w_full().gap(10.0);
    if tests.is_empty() {
        return section.child(muted("Not tested").key("vmaf-empty"));
    }
    let mut sorted: Vec<&Quality> = tests.iter().collect();
    sorted.sort_by(|a, b| b.full.cmp(&a.full).then(b.tested.cmp(&a.tested)));
    for test in sorted {
        let (tier, color) = vmaf_tier(test.score);
        let mut item = col()
            .key(if test.full {
                "vmaf-full-result"
            } else {
                "vmaf-sample-result"
            })
            .w_full()
            .gap(4.0)
            .child(inspector_rule())
            .child(
                row()
                    .w_full()
                    .pt(4.0)
                    .items_center()
                    .gap(8.0)
                    .child(
                        text(format!("{:.2}", test.score))
                            .font(type_::TITLE.mono())
                            .color(color),
                    )
                    .child(text(tier).font(type_::LABEL).color(color))
                    .child(el().grow(1.0))
                    .child(muted(if test.full { "Full title" } else { "Sample" })),
            )
            .child(
                el().w_full()
                    .h(3.0)
                    .radius(1.5)
                    .fill(Color::WHITE.alpha(0.09))
                    .a11y_hidden()
                    .child(
                        el().w_frac((test.score / 100.0).clamp(0.0, 1.0) as f32)
                            .h_full()
                            .radius(1.5)
                            .fill(color),
                    ),
            );
        if !test.full && test.duration > 0.0 {
            item = item.child(
                muted(format!(
                    "Sample range {}–{}",
                    vmaf_clock(test.start),
                    vmaf_clock(test.start + test.duration)
                ))
                .key("vmaf-range"),
            );
        }
        let mut meta = Vec::new();
        if test.width > 0 && test.height > 0 {
            meta.push(format!("{} × {}", test.width, test.height));
        }
        if let Some(rate) = fps_text(&test.rate) {
            meta.push(rate);
        }
        if test.frames > 0 {
            meta.push(format!("{} frames", test.frames));
        }
        if !test.model.is_empty() {
            meta.push(test.model.clone());
        }
        if !meta.is_empty() {
            item = item.child(
                text(meta.join(" · "))
                    .key("vmaf-metadata")
                    .color(theme().text_secondary)
                    .wrap(),
            );
        }
        if test.tested > 0
            && let Ok(date) = time::OffsetDateTime::from_unix_timestamp(test.tested / 1000)
        {
            item = item.child(
                muted(format!(
                    "Tested {} UTC",
                    date.format(time::macros::format_description!(
                        "[year]-[month]-[day] [hour]:[minute]"
                    ))
                    .unwrap_or_default()
                ))
                .key("vmaf-tested"),
            );
        }
        if !test.raw.is_empty() {
            item = item.child(
                text(format!("Raw: {}", basename(&test.raw)))
                    .key("vmaf-raw")
                    .color(theme().text_secondary)
                    .wrap(),
            );
        }
        if !test.output.is_empty() {
            item = item.child(
                text(format!("Output: {}", basename(&test.output)))
                    .key("vmaf-output")
                    .color(theme().text_secondary)
                    .wrap(),
            );
        }
        section = section.child(item);
    }
    section
}

fn property(label: impl Into<String>, value: impl Into<String>) -> El {
    inspector_property(label, value, type_::BODY)
}

fn numeric_property(label: impl Into<String>, value: impl Into<String>) -> El {
    inspector_property(label, value, type_::BODY.mono())
}

fn inspector_property(
    label: impl Into<String>,
    value: impl Into<String>,
    font: rune::TextStyle,
) -> El {
    let label = label.into();
    row()
        .key(format!("property-{label}"))
        .w_full()
        .items_start()
        .gap(12.0)
        .py(3.0)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(theme().text_secondary)
                .w(112.0)
                .wrap(),
        )
        .child(
            text(value.into())
                .font(font)
                .color(theme().text)
                .align(Align::End)
                .wrap()
                .grow(1.0)
                .min_w(0.0),
        )
}

fn codec(stream: &Stream) -> String {
    match stream.codec_name.as_deref() {
        Some("h264") => "H.264".into(),
        Some("hevc") => "H.265".into(),
        Some("ac3") => "AC-3".into(),
        Some("eac3") => "E-AC-3".into(),
        Some("truehd") => "TrueHD".into(),
        Some(codec) => codec.to_uppercase(),
        None => "Unknown codec".into(),
    }
}

fn resolution(stream: &Stream) -> Option<String> {
    let (w, h) = (stream.width?, stream.height?);
    (w > 0 && h > 0).then(|| format!("{w} × {h}"))
}

fn positive(value: Option<&str>) -> Option<f64> {
    value?
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite() && *number > 0.0)
}

fn bitrate(value: Option<&str>) -> Option<String> {
    positive(value).map(|rate| {
        if rate >= 1e6 {
            format!("{:.2} Mb/s", rate / 1e6)
        } else {
            format!("{:.1} kb/s", rate / 1000.0)
        }
    })
}

fn stream_summary(stream: &Stream) -> String {
    let tags = stream.tags.as_ref();
    let details = [
        Some(codec(stream)),
        resolution(stream),
        stream.channels.map(|n| format!("{n} channels")),
        stream.channel_layout.clone(),
        positive(stream.sample_rate.as_deref()).map(|rate| format!("{} kHz", rate / 1000.0)),
        bitrate(stream.bit_rate.as_deref()),
        tags.and_then(|tags| tags.language.as_deref())
            .filter(|lang| *lang != "und")
            .map(str::to_uppercase),
        tags.and_then(|tags| tags.title.clone()),
    ];
    details
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

#[cfg(not(target_arch = "wasm32"))]
fn sample_controls(s: &State, info: &Inspection) -> El {
    const POSITIONS: [u8; 6] = [0, 10, 25, 50, 75, 90];
    const LABELS: [&str; 6] = ["0%", "10%", "25%", "50%", "75%", "90%"];
    let copy: FileCopy = info.copy.clone();
    let (label, side) = (info.label.clone(), info.side);
    let selected = POSITIONS
        .iter()
        .position(|position| *position == s.position)
        .unwrap_or(1);
    let mut positions = segmented_control(&LABELS, Some(selected))
        .key("sample-position")
        .label("Sample start")
        .fit()
        .on_pick(|s: &mut State, index, _| {
            s.position = POSITIONS[index];
        });
    for (index, position) in POSITIONS.iter().enumerate() {
        positions = positions.segment_key(index, format!("sample-{position}"));
    }
    col()
        .gap(5.0)
        .child(muted("Sample start"))
        .child(positions.build(segmented_kit()))
        .child(
            Button::new("Play 12s")
                .variant(ButtonVariant::Outline)
                .icon(&icons::PLAY)
                .on_press(move |s: &mut State| s.start_preview(label.clone(), side, &copy))
                .build(kit())
                .key("play")
                .w_fit(),
        )
}

#[cfg(not(target_arch = "wasm32"))]
pub fn player(preview: &Preview) -> El {
    let mut controls = row()
        .gap(10.0)
        .items_center()
        .child(heading(&preview.title).grow(1.0));
    if let Some(action) = preview.playback_action() {
        let icon = if action == "Pause" {
            &icons::PAUSE
        } else {
            &icons::PLAY
        };
        controls = controls.child(icon_button("pause-preview", action, icon, |s| {
            if let Some(preview) = &mut s.preview {
                preview.toggle_pause();
            }
        }));
    }
    col()
        .grow(1.0)
        .min_h(0.0)
        .gap(9.0)
        .child(controls.child(icon_button(
            "close-preview",
            "Close preview",
            &icons::CLOSE,
            |s| s.preview = None,
        )))
        .child(
            el().key("video")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .fill(theme().control_track)
                .video(&preview.player, SurfaceFit::Fit),
        )
        .child(muted(format!("{} · {}", preview.side, preview.status())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(kind: Option<&str>, input: &str, output: &str, browse: Option<&str>) -> Job {
        Job {
            id: 1,
            label: "Job".into(),
            status: "running".into(),
            finished: false,
            percent: 25.0,
            error: None,
            elapsed_seconds: 10.0,
            remaining_seconds: Some(70.0),
            speed: Some("1.5".into()),
            bytes: 0,
            transfer_bytes_per_second: None,
            transfer_total_bytes: 0,
            can_pause: false,
            cleaning_up: false,
            transfer_phase: None,
            media: Some(media_client::JobMedia {
                folder: Some("Film (2020) [imdbid-tt1234567]".into()),
                input: Some(input.into()),
                output: Some(output.into()),
                kind: kind.map(str::to_owned),
                browse_path: browse.map(str::to_owned),
            }),
            encode_pass: None,
            queued_at: None,
            ended_at: None,
        }
    }

    fn file(name: &str, tree: Tree) -> TitleFile {
        TitleFile {
            id: name.into(),
            tree,
            name: name.into(),
            local: None,
            remote: None,
            source: None,
            check: None,
        }
    }

    #[test]
    fn prefers_the_latest_full_vmaf_result() {
        let copy = FileCopy {
            vmaf: vec![
                Quality {
                    score: 98.0,
                    full: true,
                    tested: 100,
                    ..Quality::default()
                },
                Quality {
                    score: 99.0,
                    full: false,
                    tested: 200,
                    ..Quality::default()
                },
                Quality {
                    score: 97.0,
                    full: true,
                    tested: 300,
                    ..Quality::default()
                },
            ],
            ..FileCopy::default()
        };
        let primary = primary_vmaf(&copy).unwrap();
        assert_eq!(primary.score, 97.0);
        assert_eq!(vmaf_tier(95.0).0, "Excellent");
        assert_eq!(vmaf_tier(80.0).0, "Fair");
    }

    #[test]
    fn places_progress_on_the_side_being_written() {
        let folder = "Film (2020) [imdbid-tt1234567]";
        let raw_root = format!("raw/movie/{folder}");
        let raw = format!("{raw_root}/Film.mkv");
        let compressed_root = format!("compressed/movie/{folder}");
        let compressed = format!("{compressed_root}/Film.mp4");
        let remote = format!("host:/jellyfin/{compressed}");
        let compressed_file = file("Film.mp4", Tree::Compressed);
        let raw_file = file("Film.mkv", Tree::Raw);

        let encode = job(None, &raw, &compressed, None);
        assert_eq!(
            job_location(&encode, &raw_file, &raw_root, &raw, &raw),
            Some(Side::Local)
        );
        assert_eq!(
            job_location(
                &encode,
                &compressed_file,
                &compressed_root,
                &compressed,
                &compressed
            ),
            None
        );

        let vmaf = job(Some("vmaf"), "", &compressed, None);
        assert_eq!(
            job_location(
                &vmaf,
                &compressed_file,
                &compressed_root,
                &compressed,
                &compressed
            ),
            Some(Side::Local)
        );
        assert_eq!(job_location(&vmaf, &raw_file, &raw_root, &raw, &raw), None);

        let upload = job(
            Some("transfer"),
            "Film.mp4",
            &remote,
            Some(&compressed_root),
        );
        assert_eq!(
            job_location(
                &upload,
                &compressed_file,
                &compressed_root,
                &compressed,
                &compressed
            ),
            Some(Side::Local)
        );

        let download = job(Some("download"), &remote, "", None);
        assert_eq!(
            job_location(
                &download,
                &compressed_file,
                &compressed_root,
                &compressed,
                &compressed
            ),
            Some(Side::Remote)
        );
    }
}
