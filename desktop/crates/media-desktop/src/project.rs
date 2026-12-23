use media_client::{FileCopy, Job, Kind, Quality, Side, Stream, Tag, TitleFile, Tree};
use rune::tok::{self, type_};
use rune::{Color, El, ScrollSpec, Spring, SurfaceFit, Transition, col, el, row, text};

use crate::icons;
use crate::library::{image, search_field, tree_name, version_tabs};
use crate::player::Preview;
use crate::state::{Inspection, Project, State};
use crate::view::{
    body, button, glyph, heading, icon_button, icon_text_button, interactive, job_ring,
    load_status, muted, size, theme,
};

const INSPECTOR_WIDTH: f32 = 370.0;
const INSPECTOR_GAP: f32 = 14.0;

pub fn workspace(s: &State, project: &Project) -> El {
    let active = s.active_inspection();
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
        let panel = file_info(s, info, tabs);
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
        .child(page(s, project))
        .child(inspector)
}

fn page(s: &State, project: &Project) -> El {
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
    let artwork = col().gap(6.0).child(body("Artwork")).child(
        row()
            .gap(10.0)
            .child(
                col()
                    .gap(4.0)
                    .child(image(poster, (78.0, 117.0), "Poster"))
                    .child(muted("Poster")),
            )
            .child(
                col()
                    .gap(4.0)
                    .child(image(project.thumb.as_ref(), (208.0, 117.0), "Thumb"))
                    .child(muted("Thumb")),
            ),
    );
    let hero = row()
        .w_full()
        .padding(16.0)
        .gap(16.0)
        .radius(10.0)
        .fill(theme().control_track)
        .child(overview)
        .child(artwork);
    col()
        .key("project-main")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(10.0)
        .child(
            row()
                .gap(8.0)
                .child(icon_text_button(
                    "back-library",
                    "Back to Library",
                    &icons::ARROW_LEFT,
                    false,
                    State::close_project,
                ))
                .child(el().grow(1.0))
                .child(icon_text_button(
                    "recheck-files",
                    "Recheck files",
                    &icons::REFRESH,
                    false,
                    State::refresh_detail,
                )),
        )
        .child(
            col()
                .key("project-scroll")
                .grow(1.0)
                .min_h(0.0)
                .gap(12.0)
                .scroll(ScrollSpec::default())
                .child(hero)
                .child(files(s, project)),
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

fn file_jobs<'a>(s: &'a State, file: &TitleFile, side: Side) -> Vec<&'a Job> {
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

fn files(s: &State, project: &Project) -> El {
    let mut pane = col()
        .key("files")
        .w_full()
        .padding(14.0)
        .gap(9.0)
        .radius(10.0)
        .fill(theme().control_track);
    let inventory = s.detail.value.as_ref().and_then(|detail| {
        detail
            .inventories
            .iter()
            .find(|inv| inv.tree == project.tree)
    });
    let local_error = inventory.and_then(|inv| inv.local_error.as_deref());
    let remote_error = inventory.and_then(|inv| inv.remote_error.as_deref());
    let query = project.query.text.trim().to_lowercase();
    let mut matching: Vec<_> = s
        .detail
        .value
        .iter()
        .flat_map(|detail| &detail.files)
        .filter(|file| {
            file.tree == project.tree
                && (!project.missing_only
                    || (local_error.is_none()
                        && remote_error.is_none()
                        && file.remote.is_none()
                        && file
                            .local
                            .as_ref()
                            .is_some_and(|copy| copy.is_video() && !copy.read_only)))
                && (file.name.to_lowercase().contains(&query)
                    || file_label(s, file).to_lowercase().contains(&query)
                    || file
                        .remote
                        .as_ref()
                        .is_some_and(|copy| copy.name.to_lowercase().contains(&query)))
        })
        .collect();
    matching
        .sort_by_cached_key(|file| (file_label(s, file).to_lowercase(), file.name.to_lowercase()));
    pane = pane
        .child(heading(format!("Files · {}", matching.len())))
        .child(version_tabs(project.tree))
        .child(
            row()
                .gap(8.0)
                .child(
                    search_field(
                        "file-search",
                        "Find files",
                        &project.query,
                        |s: &mut State| {
                            &mut s.project.as_mut().expect("project search field").query
                        },
                    )
                    .grow(1.0)
                    .min_w(0.0),
                )
                .child(button(
                    "not-on-jellyfin",
                    "Not on Jellyfin",
                    project.missing_only,
                    |s| {
                        if let Some(project) = &mut s.project {
                            project.missing_only = !project.missing_only;
                        }
                    },
                )),
        );
    if let Some(status) = load_status(&s.detail, "file comparison") {
        pane = pane.child(status);
    }
    for (side, error) in [(Side::Local, local_error), (Side::Remote, remote_error)] {
        if let Some(error) = error {
            pane = pane.child(
                text(format!("{side}: {error}"))
                    .color(theme().text_secondary)
                    .wrap(),
            );
        }
    }
    if matching.is_empty() && s.detail.value.is_some() {
        pane = pane.child(muted("No files match this view."));
    }
    pane.children(
        matching
            .into_iter()
            .map(|file| file_row(s, file, local_error.is_some(), remote_error.is_some())),
    )
}

fn file_tag(file: &TitleFile) -> Option<&Tag> {
    file.local
        .as_ref()
        .and_then(|copy| copy.tag.as_ref())
        .or_else(|| file.remote.as_ref().and_then(|copy| copy.tag.as_ref()))
}

fn file_label(s: &State, file: &TitleFile) -> String {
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

fn file_row(s: &State, file: &TitleFile, local_error: bool, remote_error: bool) -> El {
    let label = file_label(s, file);
    let mut row_header = row().gap(6.0).items_center().child(body(&label).grow(1.0));
    if let Some(copy) = &file.check {
        if copy.verified {
            row_header = row_header.child(muted("Verified copy"));
        } else if copy.checking {
            row_header = row_header.child(muted("Checking copy…"));
        }
    }
    let mut card = col()
        .key(file.id.clone())
        .w_full()
        .gap(6.0)
        .py(8.0)
        .child(row_header)
        .child(
            row()
                .gap(10.0)
                .child(location(s, file, &label, Side::Local, local_error))
                .child(location(s, file, &label, Side::Remote, remote_error)),
        );
    if let Some(source) = &file.source {
        if let Some(path) = &source.path {
            card = card.child(muted(format!(
                "Raw source ({}) · {}",
                source.kind,
                path.rsplit('/').next().unwrap_or(path)
            )));
        } else if source.kind == "none" {
            card = card.child(muted("No Raw source linked"));
        }
    }
    card
}

fn location(s: &State, file: &TitleFile, label: &str, side: Side, unavailable: bool) -> El {
    let copy = match side {
        Side::Local => &file.local,
        Side::Remote => &file.remote,
    };
    let panel = col()
        .grow(1.0)
        .min_w(0.0)
        .padding(10.0)
        .gap(5.0)
        .radius(7.0)
        .fill(theme().bg);
    let side_icon = if side == Side::Local {
        &icons::LOCAL
    } else {
        &icons::REMOTE
    };
    let Some(copy) = copy else {
        return panel
            .child(
                row()
                    .gap(6.0)
                    .items_center()
                    .child(glyph(side_icon, 15.0, theme().text_secondary))
                    .child(body(side.to_string())),
            )
            .child(muted(if unavailable {
                "Unavailable"
            } else {
                "No copy"
            }));
    };
    let copy_target = copy.clone();
    let title = label.to_owned();
    let info_key = match side {
        Side::Local => "info-local",
        Side::Remote => "info-remote",
    };
    let jobs = file_jobs(s, file, side);
    let active_job = jobs.iter().copied().find(|job| job.status != "queued");
    let queued = jobs.iter().filter(|job| job.status == "queued").count();
    let mut header = row()
        .items_center()
        .gap(6.0)
        .child(glyph(side_icon, 15.0, theme().text_secondary))
        .child(body(side.to_string()));
    if queued > 0 {
        header = header.child(interactive(
            el().key(format!("queued-{side}-{}", file.id))
                .role("button")
                .label(format!("{queued} queued · Open queue"))
                .focusable(true)
                .px(6.0)
                .h(20.0)
                .items_center()
                .radius(10.0)
                .fill(theme().control_track)
                .on_press(|s: &mut State| s.open_queue())
                .child(
                    text(format!("{queued} queued"))
                        .font(type_::LABEL)
                        .color(tok::accent(0, true)),
                ),
        ));
    }
    header = header.child(el().grow(1.0));
    let mut body_col = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(4.0)
        .child(header)
        .child(muted(if copy.name.is_empty() {
            &file.name
        } else {
            &copy.name
        }))
        .child(muted(size(copy.bytes)));
    if let Some(score) = primary_vmaf(copy) {
        let extra = copy.vmaf.len().saturating_sub(1);
        let mut row = row().gap(6.0).items_center().child(vmaf_badge(score));
        if extra > 0 {
            row = row.child(muted(format!("+{extra} tests")));
        }
        body_col = body_col.child(row);
    }
    let mut card = row()
        .grow(1.0)
        .min_w(0.0)
        .padding(10.0)
        .gap(10.0)
        .items_center()
        .radius(7.0)
        .fill(theme().bg)
        .child(body_col);
    if let Some(job) = active_job {
        card = card.child(
            col()
                .gap(2.0)
                .items_center()
                .child(job_ring(s, job, 28.0))
                .child(muted(task_word(job))),
        );
    }
    interactive(
        card.key(info_key)
            .role("button")
            .label(format!("Open file information · {side} · {label}"))
            .focusable(true)
            .on_press(move |s: &mut State| s.inspect(title.clone(), side, copy_target.clone())),
    )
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

fn file_info(s: &State, info: &Inspection, tabs: &[Inspection]) -> El {
    let tree = if info.copy.path.starts_with("raw/") {
        Tree::Raw
    } else {
        Tree::Compressed
    };
    let filename = info.copy.path.rsplit('/').next().unwrap_or(&info.copy.path);
    let mut content = col()
        .key(format!("file-info-scroll-{}", info.key))
        .transition(Transition::none())
        .grow(1.0)
        .min_h(0.0)
        .gap(7.0)
        .scroll(ScrollSpec::default())
        .child(
            text(filename.to_owned())
                .color(theme().text_secondary)
                .wrap(),
        )
        .child(property("Size", size(info.copy.bytes)));
    if info.copy.modified != 0
        && let Ok(date) = time::OffsetDateTime::from_unix_timestamp(info.copy.modified / 1000)
    {
        content = content.child(property(
            "Modified",
            date.format(time::macros::format_description!(
                "[year]-[month]-[day] [hour]:[minute]:[second] UTC"
            ))
            .unwrap_or_default(),
        ));
    }
    if let Some(probe) = info
        .details
        .value
        .as_ref()
        .and_then(|details| details.probe.as_ref())
    {
        let video = probe
            .streams
            .iter()
            .find(|stream| stream.codec_type == "video");
        if let Some(resolution) = video.and_then(resolution) {
            content = content.child(property("Resolution", resolution));
        }
        if let Some(format) = &probe.format {
            if let Some(duration) = positive(format.duration.as_deref()) {
                let secs = duration as u64;
                content = content.child(property(
                    "Duration",
                    format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60),
                ));
            }
            if let Some(rate) = bitrate(format.bit_rate.as_deref()) {
                content = content.child(property("Overall bitrate", rate));
            }
            if let Some(name) = &format.format_name {
                content = content.child(property("Container", name));
            }
        }
        if let Some(video) = video {
            content = content.child(property("Video", codec(video)));
        }
        for (index, track) in probe
            .streams
            .iter()
            .filter(|stream| stream.codec_type == "audio")
            .take(2)
            .enumerate()
        {
            content = content.child(property(
                format!("Audio {}", index + 1),
                stream_summary(track),
            ));
        }
    }
    if !info.copy.vmaf.is_empty()
        || (info.side == Side::Local && tree == Tree::Compressed && info.copy.is_video())
    {
        content = content.child(vmaf_section(&info.copy.vmaf));
    }
    if info.copy.is_video() {
        content = content.children(load_status(&info.details, "file information"));
        if let Some(error) = info
            .details
            .value
            .as_ref()
            .and_then(|details| details.probe_error.as_deref())
        {
            content = content.child(text(error.to_owned()).color(theme().text).wrap());
        }
        if tree == Tree::Compressed {
            content = content.child(sample_controls(s, info));
        }
        content = content.child(heading("Stream details"));
        if let Some(probe) = info
            .details
            .value
            .as_ref()
            .and_then(|details| details.probe.as_ref())
        {
            for stream in &probe.streams {
                content = content.child(
                    col()
                        .padding(8.0)
                        .gap(4.0)
                        .radius(6.0)
                        .fill(theme().bg)
                        .child(body(format!(
                            "#{} · {} · {}",
                            stream.index,
                            stream.codec_type,
                            codec(stream)
                        )))
                        .child(
                            text(stream_summary(stream))
                                .color(theme().text_secondary)
                                .wrap(),
                        ),
                );
            }
        }
        if !info.details.pending {
            content = content.child(row().child(icon_text_button(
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
        if let Some(encoding) = info
            .details
            .value
            .as_ref()
            .and_then(|details| details.encoding.as_ref())
            .and_then(|encoding| encoding.as_object())
        {
            content = content.child(heading("Compression settings")).children(
                encoding
                    .iter()
                    .filter(|(_, value)| !value.is_null())
                    .map(|(key, value)| {
                        property(
                            key,
                            value
                                .as_str()
                                .map_or_else(|| value.to_string(), str::to_owned),
                        )
                    }),
            );
        }
    }
    col()
        .key("file-info")
        .transition(Transition::none())
        .role("region")
        .label("File information")
        .w(INSPECTOR_WIDTH)
        .shrink_by(0.0)
        .h_full()
        .min_h(0.0)
        .padding(16.0)
        .gap(12.0)
        .radius(10.0)
        .fill(theme().control_track)
        .child({
            let count = tabs.len() as f32;
            let width = if tabs.len() == 1 {
                300.0
            } else {
                ((338.0 - 4.0 * (count - 1.0)) / count).max(150.0)
            };
            row()
                .key("inspection-tabs")
                .w_full()
                .gap(4.0)
                .scroll_x()
                .children(
                    tabs.iter()
                        .map(|tab| inspection_tab(tab, width, tab.key == info.key)),
                )
        })
        .child(
            row()
                .items_center()
                .gap(8.0)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .child(muted(format!("{} · {}", info.side, tree_name(tree))))
                        .child(heading(&info.label)),
                )
                .child(icon_button(
                    "close-file-info",
                    "Close file information",
                    &icons::CLOSE,
                    State::close_active_inspection,
                )),
        )
        .child(content)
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
        .gap(2.0)
        .items_center()
        .radius(6.0)
        .fill(if selected {
            tok::accent(0, true).alpha(0.30)
        } else {
            theme().bg
        })
        .child(interactive(
            el().key(tab_id)
                .role("tab")
                .label(label.clone())
                .a11y_selected(selected)
                .focusable(true)
                .grow(1.0)
                .min_w(0.0)
                .px(8.0)
                .h(30.0)
                .items_center()
                .on_press(move |s: &mut State| s.select_inspection(key.clone()))
                .child(body(label)),
        ))
        .child(interactive(
            el().key(close_id)
                .role("button")
                .label(format!("Close {side} · {}", tab.label))
                .focusable(true)
                .size(26.0, 26.0)
                .center()
                .radius(5.0)
                .on_press(move |s: &mut State| s.close_inspection(&close_key))
                .child(glyph(&icons::CLOSE, 12.0, theme().text_secondary)),
        ))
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
    el().px(8.0)
        .h(21.0)
        .items_center()
        .radius(10.5)
        .fill(color.alpha(0.16))
        .border(1.0, color.alpha(0.30))
        .child(
            text(format!("VMAF {:.1} · {mode}", test.score))
                .font(type_::LABEL)
                .color(color),
        )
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
    let mut section = col()
        .w_full()
        .gap(8.0)
        .padding(10.0)
        .radius(8.0)
        .fill(theme().bg)
        .child(body("VMAF quality"));
    if tests.is_empty() {
        return section.child(muted("Not tested"));
    }
    let mut sorted: Vec<&Quality> = tests.iter().collect();
    sorted.sort_by(|a, b| b.full.cmp(&a.full).then(b.tested.cmp(&a.tested)));
    for (index, test) in sorted.into_iter().enumerate() {
        let (tier, color) = vmaf_tier(test.score);
        let mut item = col()
            .key(format!("vmaf-{index}"))
            .w_full()
            .gap(4.0)
            .padding(8.0)
            .radius(6.0)
            .fill(theme().control_track)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(8.0)
                    .child(
                        text(format!("{:.2}", test.score))
                            .font(type_::TITLE)
                            .color(color),
                    )
                    .child(text(tier).font(type_::LABEL).color(color))
                    .child(el().grow(1.0))
                    .child(muted(if test.full { "Full title" } else { "Sample" })),
            );
        if !test.full && test.duration > 0.0 {
            item = item.child(muted(format!(
                "Sample range {}–{}",
                vmaf_clock(test.start),
                vmaf_clock(test.start + test.duration)
            )));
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
            item = item.child(text(meta.join(" · ")).color(theme().text_secondary).wrap());
        }
        if test.tested > 0
            && let Ok(date) = time::OffsetDateTime::from_unix_timestamp(test.tested / 1000)
        {
            item = item.child(muted(format!(
                "Tested {} UTC",
                date.format(time::macros::format_description!(
                    "[year]-[month]-[day] [hour]:[minute]"
                ))
                .unwrap_or_default()
            )));
        }
        if !test.raw.is_empty() {
            item = item.child(
                text(format!("Raw: {}", basename(&test.raw)))
                    .color(theme().text_secondary)
                    .wrap(),
            );
        }
        if !test.output.is_empty() {
            item = item.child(
                text(format!("Output: {}", basename(&test.output)))
                    .color(theme().text_secondary)
                    .wrap(),
            );
        }
        section = section.child(item);
    }
    section
}

fn property(label: impl Into<String>, value: impl Into<String>) -> El {
    row()
        .w_full()
        .items_start()
        .gap(12.0)
        .py(3.0)
        .child(muted(label).w(112.0))
        .child(
            text(value.into())
                .font(type_::BODY)
                .color(theme().text)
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

fn sample_controls(s: &State, info: &Inspection) -> El {
    let copy: FileCopy = info.copy.clone();
    let (label, side) = (info.label.clone(), info.side);
    col()
        .gap(5.0)
        .child(muted("Sample start"))
        .child(
            row()
                .gap(4.0)
                .children([0, 10, 25, 50, 75, 90].into_iter().map(|position| {
                    button(
                        format!("sample-{position}"),
                        format!("{position}%"),
                        s.position == position,
                        move |s| s.position = position,
                    )
                })),
        )
        .child(row().child(icon_text_button(
            "play",
            "Play 12s",
            &icons::PLAY,
            false,
            move |s| s.start_preview(label.clone(), side, &copy),
        )))
}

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
