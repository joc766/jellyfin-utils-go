use media_client::{FileCopy, Job, Kind, Side, Stream, Tag, Title, TitleFile, Tree};
use rune::tok::{self, type_};
use rune::{El, ScrollSpec, SurfaceFit, col, el, row, text};

use crate::icons;
use crate::library::{image, job_text, search_field, tree_name, version_tabs};
use crate::player::Preview;
use crate::state::{Inspection, Project, State, job_folder};
use crate::view::{
    body, button, glyph, heading, icon_button, icon_text_button, interactive, job_action, job_ring,
    job_summary, load_status, muted, size, theme,
};

pub fn page(s: &State, project: &Project) -> El {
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
    let active = title_jobs(s, project);
    let mut scroll = col()
        .key("project-scroll")
        .grow(1.0)
        .min_h(0.0)
        .gap(12.0)
        .scroll(ScrollSpec::default())
        .child(hero);
    if !active.is_empty() {
        scroll = scroll.child(active_jobs_panel(s, &active));
    }
    col()
        .grow(1.0)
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
        .child(scroll.child(files(s, project)))
}

fn title_jobs<'a>(s: &'a State, project: &Project) -> Vec<&'a Job> {
    s.jobs
        .value
        .iter()
        .flat_map(|page| &page.jobs)
        .filter(|job| !job.finished && job_in_title(job, &project.title))
        .collect()
}

fn job_in_title(job: &Job, title: &Title) -> bool {
    let Some(folder) = job_folder(job) else {
        return false;
    };
    let imdb = media_client::imdb_id(folder);
    title.folder == folder
        || title.raw_folder == folder
        || title.compressed_folder == folder
        || imdb.is_some_and(|id| title.imdb().as_deref() == Some(id.as_str()))
}

fn active_jobs_panel(s: &State, jobs: &[&Job]) -> El {
    col()
        .w_full()
        .padding(14.0)
        .gap(8.0)
        .radius(10.0)
        .fill(theme().control_track)
        .child(heading(format!("In progress · {}", jobs.len())))
        .children(jobs.iter().map(|job| active_job_row(s, job)))
}

fn active_job_row(s: &State, job: &Job) -> El {
    let file = job
        .media
        .as_ref()
        .and_then(|media| media.output.as_deref().or(media.input.as_deref()))
        .and_then(|path| path.rsplit('/').next())
        .filter(|name| !name.is_empty());
    let mut details = vec![job_summary(job)];
    if let Some(file) = file {
        details.push(file.to_owned());
    }
    row()
        .gap(10.0)
        .items_center()
        .child(job_ring(s, job, 36.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(body(format!("{} · #{}", job_action(job), job.id)))
                .child(muted(details.join(" · "))),
        )
}

fn file_jobs<'a>(s: &'a State, file: &TitleFile) -> Vec<&'a Job> {
    let Some(detail) = s.detail.value.as_ref() else {
        return Vec::new();
    };
    let Some(inventory) = detail.inventories.iter().find(|inv| inv.tree == file.tree) else {
        return Vec::new();
    };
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
    let remote_root = format!("{tree}/{kind}/{}", inventory.remote_folder);
    let remote_path = format!("{remote_root}/{remote_name}");
    s.jobs
        .value
        .iter()
        .flat_map(|page| &page.jobs)
        .filter(|job| {
            !job.finished && job_matches_file(job, file, &local_root, &local_path, &remote_path)
        })
        .collect()
}

fn job_matches_file(
    job: &Job,
    file: &TitleFile,
    local_root: &str,
    local_path: &str,
    remote_path: &str,
) -> bool {
    let Some(media) = &job.media else {
        return false;
    };
    match media.kind.as_deref() {
        Some("download") => {
            media.output.as_deref() == Some(local_path)
                || media
                    .input
                    .as_deref()
                    .is_some_and(|input| input.ends_with(&format!("/{remote_path}")))
        }
        Some("transfer") => {
            media
                .output
                .as_deref()
                .is_some_and(|output| output.ends_with(&format!("/{remote_path}")))
                || (media.input.as_deref() == Some(file.name.as_str())
                    && media.browse_path.as_deref().is_some_and(|path| {
                        path == local_root || path.starts_with(&format!("{local_root}/"))
                    }))
        }
        _ => {
            media.input.as_deref() == Some(local_path)
                || media.output.as_deref() == Some(local_path)
                || media.output.as_deref() == Some(remote_path)
        }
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
                    search_field("file-search", "Find files", &project.query)
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(|s: &mut State| {
                            &mut s.project.as_mut().expect("project search field").query
                        }),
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
    let working = file_jobs(s, file);
    if let Some(job) = working
        .iter()
        .find(|job| job.status != "queued")
        .or_else(|| working.first())
    {
        row_header = row_header
            .child(muted(format!(
                "{} · {:.0}%",
                job_action(job),
                job.percent.clamp(0.0, 100.0)
            )))
            .child(job_ring(s, job, 28.0));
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
    let tag = copy.tag.as_ref();
    let mut descriptors = vec![tree_name(file.tree).to_owned(), size(copy.bytes)];
    if let Some(height) = tag.and_then(|tag| tag.height).filter(|height| *height != 0) {
        descriptors.push(format!("{height}p"));
    }
    if let Some(version) = tag
        .and_then(|tag| tag.version.as_deref())
        .filter(|version| !version.is_empty())
    {
        descriptors.push(version.to_owned());
    }
    let access = format!("File information · {side} · {label}");
    let copy_target = copy.clone();
    let title = label.to_owned();
    let info_key = match side {
        Side::Local => "info-local",
        Side::Remote => "info-remote",
    };
    let job = s.jobs.value.iter().flat_map(|page| &page.jobs).find(|job| {
        !job.finished
            && job
                .media
                .as_ref()
                .is_some_and(|media| match (side, media.kind.as_deref()) {
                    (Side::Remote, Some("transfer")) => {
                        media.output.as_deref().is_some_and(|path| {
                            path.strip_suffix(&copy.path)
                                .is_some_and(|base| base.ends_with('/'))
                        })
                    }
                    (Side::Local, Some("transfer")) => {
                        media.input.as_deref() == Some(copy.path.as_str())
                    }
                    (Side::Local, _) => {
                        media.output.as_deref() == Some(copy.path.as_str())
                            || media.input.as_deref() == Some(copy.path.as_str())
                    }
                    (Side::Remote, _) => false,
                })
    });
    panel
        .child(
            row()
                .items_center()
                .gap(7.0)
                .child(glyph(side_icon, 15.0, theme().text_secondary))
                .child(body(side.to_string()).grow(1.0))
                .child(icon_button(info_key, access, &icons::INFO, move |s| {
                    s.inspect(title.clone(), side, copy_target.clone())
                })),
        )
        .child(muted(if copy.name.is_empty() {
            &file.name
        } else {
            &copy.name
        }))
        .child(muted(descriptors.join(" · ")))
        .children(job.map(|job| muted(job_text(job))))
        .children(copy.vmaf.iter().map(|score| {
            muted(format!(
                "VMAF {:.2} · {}",
                score.score,
                if score.full { "Full" } else { "Sample" }
            ))
        }))
}

pub fn file_info(s: &State, info: &Inspection) -> El {
    let tree = if info.copy.path.starts_with("raw/") {
        Tree::Raw
    } else {
        Tree::Compressed
    };
    let filename = info.copy.path.rsplit('/').next().unwrap_or(&info.copy.path);
    let mut content = col()
        .key("file-info-scroll")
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
        .role("region")
        .label("File information")
        .w(370.0)
        .h_full()
        .min_h(0.0)
        .padding(16.0)
        .gap(12.0)
        .radius(10.0)
        .fill(theme().control_track)
        .child({
            let count = s.inspections.len().max(1) as f32;
            let width = if s.inspections.len() <= 1 {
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
                    s.inspections
                        .iter()
                        .map(|tab| inspection_tab(s, tab, width)),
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

fn inspection_tab(s: &State, tab: &Inspection, width: f32) -> El {
    let selected = s.active_inspection.as_deref() == Some(tab.key.as_str());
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
            transfer_bytes_per_second: None,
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
    fn matches_transfer_vmaf_and_encode_jobs_to_title_files() {
        let folder = "Film (2020) [imdbid-tt1234567]";
        let raw = format!("raw/movie/{folder}/Film.mkv");
        let compressed = format!("compressed/movie/{folder}/Film.mp4");
        let local_root = format!("compressed/movie/{folder}");
        let remote = format!("host:/jellyfin/{compressed}");
        let compressed_file = file("Film.mp4", Tree::Compressed);
        let raw_file = file("Film.mkv", Tree::Raw);

        assert!(job_matches_file(
            &job(None, &raw, &compressed, None),
            &compressed_file,
            &local_root,
            &compressed,
            &compressed
        ));
        assert!(job_matches_file(
            &job(Some("vmaf"), "", &compressed, None),
            &compressed_file,
            &local_root,
            &compressed,
            &compressed
        ));
        assert!(job_matches_file(
            &job(Some("transfer"), "Film.mp4", &remote, Some(&local_root)),
            &compressed_file,
            &local_root,
            &compressed,
            &compressed
        ));
        assert!(job_matches_file(
            &job(Some("download"), "", &compressed, None),
            &compressed_file,
            &local_root,
            &compressed,
            &compressed
        ));
        assert!(job_matches_file(
            &job(Some("download"), &remote, "", None),
            &compressed_file,
            &local_root,
            &compressed,
            &compressed
        ));
        assert!(job_matches_file(
            &job(None, &raw, &compressed, None),
            &raw_file,
            &format!("raw/movie/{folder}"),
            &raw,
            &raw
        ));
        assert!(!job_matches_file(
            &job(Some("vmaf"), "", &compressed, None),
            &raw_file,
            &format!("raw/movie/{folder}"),
            &raw,
            &raw
        ));
    }
}
