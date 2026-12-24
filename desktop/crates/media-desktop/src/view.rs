use std::sync::{Arc, OnceLock};

use std::f32::consts::{FRAC_PI_2, TAU};

use media_client::{Job, JobAction, Kind};
use rune::tok::{self, Theme, type_};
use rune::{
    Chord, ChordKey, ChordMod, Color, Cursor, Curve, Cx, Easing, El, Icon, Key, KeyEvent, LineCap,
    Path, ScrollSpec, Shape, SurfaceFit, Transition, Tx, canvas, col, el, row, text,
};
use rune_kit_core::sortable::{SortableItem, SortableList, watch_scroll_viewport};
use rune_kit_core::{Badge, Dialog, Kit, PaletteSeed, SegmentedControl};

use crate::icons;
use crate::state::{Load, State, actions, job_folder, waiting_jobs};

const JOB_LIST: &str = "job-list";
const WAITING_LIST: &str = "waiting-jobs";
pub const TITLEBAR_HEIGHT: f32 = 38.0;

const TOGGLE_SIDEBAR_SHORTCUT: Chord = Chord::new(ChordKey::Char('b')).with(ChordMod::Primary);
const OPEN_LIBRARY_SHORTCUT: Chord = Chord::new(ChordKey::Char('1')).with(ChordMod::Primary);
const OPEN_QUEUE_SHORTCUT: Chord = Chord::new(ChordKey::Char('2')).with(ChordMod::Primary);
const FOCUS_LIBRARY_SEARCH_SHORTCUT: Chord =
    Chord::new(ChordKey::Char('f')).with(ChordMod::Primary);

fn sidebar_width(s: &State) -> f32 {
    if s.sidebar_collapsed { 52.0 } else { 164.0 }
}

pub fn theme() -> Theme {
    let colors = &kit().c;
    Theme {
        bg: colors.bg_base,
        control_track: colors.layer_02,
        text: colors.text_base,
        text_secondary: colors.text_muted,
        hover: colors.hover,
        press: colors.pressed,
        ..tok::theme(true)
    }
}

pub fn kit() -> &'static Kit {
    static KIT: OnceLock<Kit> = OnceLock::new();
    KIT.get_or_init(|| {
        // Dark gallery palette with a blue accent to match the job indicators.
        Kit::from_palette(PaletteSeed {
            bg: Color::srgb(0x0a0a0a),
            fg: Color::srgb(0xededed),
            accent: Color::srgb(0x5294ff),
        })
    })
}

pub fn job_accent() -> Color {
    kit().c.info.fg
}

pub fn queued_badge(label: impl Into<String>) -> El {
    let info = &kit().c.info;
    Badge::new(label)
        .icon(&icons::CLOCK)
        .colors(info.bg, info.fg, Some(info.border))
        .build(kit())
        .w_fit()
}

pub fn heading(label: impl Into<String>) -> El {
    text(label.into())
        .font(type_::TITLE)
        .color(theme().text)
        .truncate()
}

pub fn body(label: impl Into<String>) -> El {
    text(label.into())
        .font(type_::BODY)
        .color(theme().text)
        .truncate()
}

pub fn muted(label: impl Into<String>) -> El {
    text(label.into())
        .font(type_::LABEL)
        .color(theme().text_secondary)
        .truncate()
}

pub fn size(bytes: u64) -> String {
    for (divisor, suffix) in [(1e9, "GB"), (1e6, "MB"), (1e3, "KB")] {
        if bytes as f64 >= divisor {
            return format!("{:.1} {suffix}", bytes as f64 / divisor);
        }
    }
    format!("{bytes} B")
}

pub fn interactive(el: El) -> El {
    el.hover(theme().hover)
        .press(theme().press)
        .hover_motion(
            Curve::tween(0.08, Easing::EASE_OUT),
            Curve::tween(0.12, Easing::EASE_OUT),
        )
        .press_motion(
            Curve::tween(0.06, Easing::EASE_OUT),
            Curve::tween(0.10, Easing::EASE_OUT),
        )
        .cursor(Cursor::Pointer)
}

pub fn glyph(icon: &'static Icon, size: f32, color: Color) -> El {
    rune::icon(icon, size).color(color)
}

fn button_box(key: impl Into<String>, label: impl Into<String>, selected: bool) -> El {
    let colors = &kit().c;
    el().key(key.into())
        .role("button")
        .label(label.into())
        .focusable(true)
        .h(32.0)
        .radius(7.0)
        .items_center()
        .fill(if selected {
            colors.bg_accent
        } else {
            colors.layer_03
        })
}

pub fn button(
    key: impl Into<String>,
    label: impl Into<String>,
    selected: bool,
    action: impl Fn(&mut State) + 'static,
) -> El {
    let label = label.into();
    interactive(
        button_box(key, label.clone(), selected)
            .on_press(action)
            .px(10.0)
            .child(body(label)),
    )
}

pub fn icon_button(
    key: impl Into<String>,
    label: impl Into<String>,
    icon: &'static Icon,
    action: impl Fn(&mut State) + 'static,
) -> El {
    icon_button_box(key, label, icon).on_press(action)
}

pub(crate) fn icon_button_box(
    key: impl Into<String>,
    label: impl Into<String>,
    icon: &'static Icon,
) -> El {
    interactive(
        button_box(key, label, false)
            .size(32.0, 32.0)
            .center()
            .child(glyph(icon, 16.0, theme().text)),
    )
}

pub fn icon_text_button(
    key: impl Into<String>,
    label: impl Into<String>,
    icon: &'static Icon,
    selected: bool,
    action: impl Fn(&mut State) + 'static,
) -> El {
    let label = label.into();
    interactive(
        button_box(key, label.clone(), selected)
            .on_press(action)
            .px(10.0)
            .gap(6.0)
            .child(glyph(icon, 15.0, theme().text))
            .child(body(label)),
    )
}

pub fn load_status<T>(state: &Load<T>, label: &str) -> Option<El> {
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

fn titlebar(s: &State, leading_inset: f32) -> El {
    let toggle = if s.sidebar_collapsed {
        "Expand sidebar"
    } else {
        "Collapse sidebar"
    };
    // In icon-rail mode the traffic lights still need their full title-bar width.
    let rail_width = sidebar_width(s).max(leading_inset + 46.0);
    row()
        .key("window-titlebar")
        .w_full()
        .h(TITLEBAR_HEIGHT)
        .shrink_by(0.0)
        .window_drag()
        .child(
            row()
                .w(rail_width)
                .h_full()
                .shrink_by(0.0)
                .items_center()
                .justify_end()
                .pr(8.0)
                .fill(kit().c.layer_01)
                .child(
                    icon_button(
                        "toggle-sidebar",
                        toggle,
                        &rune_kit_core::shell::SIDEBAR,
                        State::toggle_sidebar,
                    )
                    .fill(Color::TRANSPARENT)
                    .help(toggle)
                    .expanded(!s.sidebar_collapsed)
                    .no_window_drag(),
                ),
        )
}

fn sidebar(s: &State) -> El {
    let collapsed = s.sidebar_collapsed;
    let active = s.jobs.value.as_ref().map_or(0, |page| {
        page.jobs.iter().filter(|job| !job.finished).count()
    });
    col()
        .key("navigation-sidebar")
        .role("navigation")
        .label("Media Manager navigation")
        .w(sidebar_width(s))
        .h_full()
        .shrink_by(0.0)
        .padding(10.0)
        .pt(16.0)
        .gap(6.0)
        .fill(kit().c.layer_01)
        .child(sidebar_button(
            collapsed,
            "library",
            "Library",
            &icons::LIBRARY,
            !s.queue_open,
            State::open_library,
        ))
        .child(sidebar_button(
            collapsed,
            "queue",
            format!("Queue · {active}"),
            &icons::QUEUE,
            s.queue_open,
            |s| s.open_queue(),
        ))
        .child(el().grow(1.0))
        .child(sidebar_web_link(collapsed))
}

fn sidebar_button(
    collapsed: bool,
    key: &'static str,
    label: impl Into<String>,
    icon: &'static Icon,
    selected: bool,
    action: impl Fn(&mut State) + 'static,
) -> El {
    let label = label.into();
    let colors = &kit().c;
    let ink = if selected {
        colors.text_base
    } else {
        colors.text_muted
    };
    let entry = row()
        .key(key)
        .role("button")
        .label(&label)
        .focusable(true)
        .h(32.0)
        .w_full()
        .items_center()
        .radius(6.0)
        .fill(if selected {
            colors.layer_03
        } else {
            Color::TRANSPARENT
        })
        .on_press(move |s: &mut State, tx: &mut Tx| {
            action(s);
            tx.instant();
        })
        .child(glyph(icon, 16.0, ink).a11y_hidden());
    interactive(if collapsed {
        entry.center().help(label)
    } else {
        entry
            .px(8.0)
            .gap(8.0)
            .child(body(label).color(ink).min_w(0.0))
    })
}

fn sidebar_web_link(collapsed: bool) -> El {
    let ink = kit().c.text_muted;
    let link = row()
        .key("open-web")
        .role("link")
        .label("Open web app")
        .focusable(true)
        .w_full()
        .h(32.0)
        .items_center()
        .radius(6.0)
        .on_press(|s: &mut State| s.open_web());
    let icon = glyph(&icons::EXTERNAL_LINK, 15.0, ink).a11y_hidden();
    interactive(if collapsed {
        link.center().help("Open web app").child(icon)
    } else {
        link.px(8.0)
            .gap(8.0)
            .child(body("Open web app").color(ink).grow(1.0).min_w(0.0))
            .child(icon)
    })
}

fn shortcuts(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if TOGGLE_SIDEBAR_SHORTCUT.matches_tx(event, tx) {
        s.toggle_sidebar();
        true
    } else if OPEN_LIBRARY_SHORTCUT.matches_tx(event, tx) {
        s.open_library();
        true
    } else if OPEN_QUEUE_SHORTCUT.matches_tx(event, tx) {
        s.open_queue();
        true
    } else if FOCUS_LIBRARY_SEARCH_SHORTCUT.matches_tx(event, tx) {
        if s.queue_open || s.preview.is_some() || s.project.is_some() {
            return false;
        }
        tx.focus("library-search", true);
        true
    } else {
        false
    }
}

pub fn app(s: &State, cx: &mut Cx<State>) -> El {
    cx.press_cursor(Cursor::Pointer);
    let chrome = cx.chrome_insets();
    let leading_inset = if cfg!(target_os = "macos") {
        chrome.leading.max(70.0)
    } else {
        chrome.leading
    };
    let connection = match (&s.connection_error, &s.jobs.error, &s.jobs.value) {
        _ if s.offline => "Offline demo".into(),
        (Some(error), _, _) | (_, Some(error), _) => format!("{} · {error}", s.server),
        (_, _, Some(_)) => format!("Connected · {}", s.server),
        _ => format!("Connecting · {}", s.server),
    };
    let mut layer = Vec::new();
    let content = if s.queue_open {
        queue(s)
    } else if let Some(preview) = &s.preview {
        crate::project::player(preview)
    } else if let Some(project) = &s.project {
        crate::project::workspace(s, project, &mut layer)
    } else {
        crate::library::page(s, &mut layer)
    };
    let running = s.jobs.value.iter().flat_map(|page| &page.jobs).find(|job| {
        !job.finished && !matches!(job.status.as_str(), "queued" | "paused") && !job.cleaning_up
    });
    let waiting = s
        .jobs
        .value
        .iter()
        .flat_map(|page| &page.jobs)
        .filter(|job| job.status == "queued")
        .count();
    let mut main = col()
        .key("main-pane")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .padding(20.0)
        .gap(14.0)
        .child(content);
    let current_job = running.filter(|_| !s.queue_open);
    if let Some(job) = current_job {
        main = main.child(current_job_bar(s, job, waiting));
    }
    let toast_inset = if current_job.is_some() { 118.0 } else { 48.0 };
    layer.extend(actions::notifications(s, toast_inset));
    actions::render_dialogs(s, &mut layer);
    if s.queue_open && s.history_open {
        history_filter_dialog(s, &mut layer);
    }
    if s.queue_open
        && !s.history_open
        && let Some(job) = s.confirm_cancel.and_then(|id| s.cancellable_job(id))
    {
        cancel_job_dialog(s, job, &mut layer);
    }
    let root = col()
        .w_full()
        .h_full()
        .fill(theme().bg)
        .pt(chrome.top)
        .on_menu_shortcut(shortcuts)
        .child(titlebar(s, leading_inset))
        .child(
            row()
                .w_full()
                .min_h(0.0)
                .grow(1.0)
                .child(sidebar(s))
                .child(main.child(muted(connection))),
        );
    rune_kit_core::root(root, layer)
}

fn cancel_job_dialog(s: &State, job: &Job, layer: &mut Vec<El>) {
    let id = job.id;
    let impact = if job.can_pause {
        "The partial transfer will be discarded."
    } else {
        "The job will stop. A running rip can discard its partial file."
    };
    Dialog::alert("cancel-job-dialog", format!("Cancel job #{id}?"))
        .open(true)
        .fit()
        .close_button(false)
        .focus_return(format!("cancel-{id}"))
        .on_close(|s: &mut State| s.confirm_cancel = None)
        .on_key(move |s: &mut State, event, _| {
            if event.key == Key::Enter {
                s.confirm_job_cancellation(id);
                return true;
            }
            false
        })
        .child(
            col()
                .gap(8.0)
                .child(heading(s.job_title(job)))
                .child(text(impact).font(type_::BODY).color(theme().text)),
        )
        .footer(
            row()
                .gap(6.0)
                .child(button("keep-job", "Keep job", false, |s| {
                    s.confirm_cancel = None
                }))
                .child(button(
                    "confirm-cancel",
                    "Confirm cancellation",
                    true,
                    move |s| {
                        s.confirm_job_cancellation(id);
                    },
                )),
        )
        .build(kit(), layer);
}

fn capitalized(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn current_job_bar(s: &State, job: &Job, waiting: usize) -> El {
    let title = s.job_title(job);
    let action = job
        .transfer_phase
        .as_deref()
        .and_then(transfer_phase_label)
        .map(str::to_owned)
        .unwrap_or_else(|| capitalized(&job_action(job)));
    let detail = if waiting > 0 {
        format!("{action} · {waiting} waiting")
    } else {
        action
    };
    let percent = job.percent.clamp(0.0, 100.0);
    let remaining = job
        .remaining_seconds
        .filter(|seconds| *seconds > 0.0)
        .map(|seconds| format!("{} left", clock_text(seconds)));
    let accent = job_accent();
    let mut bar = row()
        .w(200.0)
        .h(4.0)
        .radius(2.0)
        .fill(theme().control_track);
    if percent > 0.0 {
        bar = bar
            .child(el().grow(percent as f32).radius(2.0).fill(accent))
            .child(el().grow((100.0 - percent) as f32));
    }
    let mut bar_row = row()
        .gap(12.0)
        .items_center()
        .child(glyph(&icons::ACTIVITY, 18.0, accent))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(title).font(type_::BODY).color(theme().text).truncate())
                .child(muted(detail)),
        )
        .child(bar)
        .child(
            text(format!("{percent:.0}%"))
                .font(type_::TITLE)
                .color(accent),
        );
    if let Some(remaining) = remaining {
        bar_row = bar_row.child(muted(remaining));
    }
    interactive(
        bar_row
            .child(glyph(&icons::CHEVRON_RIGHT, 16.0, theme().text_secondary))
            .key("current-job-bar")
            .transition(Transition::none())
            .role("button")
            .label("Current job · Open queue")
            .focusable(true)
            .w_full()
            .px(14.0)
            .h(56.0)
            .radius(10.0)
            .linear_gradient(0.0, [(0.0, accent.alpha(0.22)), (1.0, accent.alpha(0.07))])
            .border(1.0, accent.alpha(0.30))
            .on_press(|s: &mut State, tx: &mut Tx| {
                s.open_queue();
                tx.instant();
            }),
    )
}

fn queue(s: &State) -> El {
    let mut pane = col()
        .key("queue-page")
        .transition(Transition::none())
        .instant_changes()
        .grow(1.0)
        .min_h(0.0)
        .gap(10.0)
        .child(heading("Queue"));
    let load = if s.history_open { &s.history } else { &s.jobs };
    pane = pane.child(
        row()
            .gap(8.0)
            .items_center()
            .child(
                SegmentedControl::new(&["Active", "History"], Some(usize::from(s.history_open)))
                    .key("queue-view")
                    .label("Queue view")
                    .segment_key(0, "active-jobs")
                    .segment_key(1, "history")
                    .icon(0, &icons::ACTIVITY)
                    .icon(1, &icons::CLOCK)
                    .fit()
                    .on_pick(|s: &mut State, index, _| {
                        if index == 1 {
                            s.history_open = true;
                            s.load_history(None);
                        } else {
                            s.history_open = false;
                        }
                    })
                    .build(kit())
                    .animated_changes(),
            )
            .child(icon_button(
                "refresh-jobs",
                "Refresh queue",
                &icons::REFRESH,
                |s| {
                    if s.history_open {
                        s.load_history(None)
                    } else {
                        s.refresh_jobs()
                    }
                },
            )),
    );
    if let Some(status) = load_status(load, "jobs") {
        pane = pane.child(status);
    }
    if s.history_open {
        return pane.child(history_view(s));
    }
    if let Some(error) = &s.queue_error {
        pane = pane.child(body(error));
    }
    if s.queue_busy && s.pending_queue_order.is_none() {
        pane = pane.child(muted("Updating queue…"));
    }
    let mut list = col()
        .key(JOB_LIST)
        .grow(1.0)
        .min_h(0.0)
        .gap(5.0)
        .scroll(ScrollSpec::default());
    if let Some(page) = &load.value {
        let mut waiting_rows: Vec<_> = waiting_jobs(page).collect();
        if let Some(order) = &s.pending_queue_order {
            waiting_rows.sort_by_cached_key(|job| {
                order
                    .iter()
                    .position(|&id| id == job.id)
                    .unwrap_or(order.len())
            });
        }
        let waiting: Arc<[u64]> = waiting_rows.iter().map(|job| job.id).collect();
        let group = |list: El, heading, statuses: &[&str]| {
            let mut group = page
                .jobs
                .iter()
                .filter(|job| !job.finished && statuses.contains(&job.status.as_str()))
                .peekable();
            if group.peek().is_some() {
                list.child(body(heading))
                    .children(group.map(|job| queue_row(s, job, &waiting)))
            } else {
                list
            }
        };
        list = group(list, "Running", &["running"]);
        if !waiting.is_empty() {
            let items = waiting_rows
                .into_iter()
                .map(|job| waiting_item(s, job, &waiting));
            let order = waiting.clone();
            let sortable = SortableList::new(WAITING_LIST)
                .label("Waiting jobs")
                .gap(5.0)
                .scroll_viewport_key(JOB_LIST)
                .state(&s.queue_sortable, |s: &mut State| &mut s.queue_sortable)
                .items(items)
                .on_move_tx(move |s, movement, tx| {
                    if let Ok(id) = movement.item_id.parse()
                        && order.get(movement.from_index) == Some(&id)
                        && movement.to_index < order.len()
                    {
                        move_waiting_job(s, &order, movement.from_index, movement.to_index, tx);
                    }
                })
                .build(kit())
                .max_w(900.0);
            list = list.child(body("Waiting")).child(sortable);
        }
        list = group(
            list,
            "Paused and stopping",
            &["paused", "pausing", "cancelling"],
        );
        if page.jobs.iter().all(|job| job.finished) {
            list = list.child(muted("No active or waiting jobs"));
        }
    }
    pane.child(watch_scroll_viewport(list, WAITING_LIST))
}

fn waiting_item(s: &State, job: &Job, waiting: &Arc<[u64]>) -> SortableItem {
    let id = job.id;
    let title = s.job_title(job);
    let card = queue_row(s, job, waiting);
    if waiting.len() < 2 {
        return SortableItem::new(id.to_string(), title, card).draggable(false);
    }
    let card = card.pl(44.0);
    if s.jobs.error.is_some() || job.cleaning_up {
        return SortableItem::new(id.to_string(), title, card).draggable(false);
    }
    let grip = interactive(
        el().key(format!("reorder-{id}"))
            .role("button")
            .label(format!("Reorder {title}"))
            .disabled(s.queue_busy)
            .absolute(8.0, 12.0)
            .size(28.0, 32.0)
            .radius(7.0)
            .center()
            .child(glyph(&icons::GRIP, 17.0, theme().text_secondary)),
    )
    .cursor(Cursor::Grab);
    SortableItem::with_handle(id.to_string(), title, move |handle| {
        card.child(handle.bind(grip))
    })
    .draggable(!s.queue_busy)
}

fn move_waiting_job(s: &mut State, waiting: &[u64], from: usize, to: usize, tx: &mut Tx) {
    let before = waiting.to_vec();
    let mut after = before.clone();
    let id = after.remove(from);
    after.insert(to, id);
    if s.queue_action(JobAction::Reorder { before, after }) {
        tx.instant();
    }
}

fn queue_row(s: &State, job: &Job, waiting: &Arc<[u64]>) -> El {
    if s.jobs.error.is_some()
        || job.cleaning_up
        || matches!(job.status.as_str(), "pausing" | "cancelling")
    {
        return job_card(s, job, job_content(s, job, None));
    }
    let id = job.id;
    let interruptible = job.transfer_phase.as_deref() != Some("publishing");
    let mut controls = row().gap(6.0);
    if let Some(i) = waiting.iter().position(|&queued| queued == id) {
        for (other, key, label, icon) in [
            (i.checked_sub(1), "up", "Move job up", &icons::ARROW_UP),
            (
                Some(i + 1).filter(|&next| next < waiting.len()),
                "down",
                "Move job down",
                &icons::ARROW_DOWN,
            ),
        ] {
            if let Some(other) = other {
                let waiting = waiting.clone();
                controls = controls.child(
                    icon_button_box(format!("{key}-{id}"), format!("{label} #{id}"), icon)
                        .disabled(s.queue_busy)
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            move_waiting_job(s, &waiting, i, other, tx);
                        }),
                );
            }
        }
    }
    if job.status == "paused" {
        controls = controls.child(
            icon_button(
                format!("resume-{id}"),
                format!("Resume job #{id}"),
                &icons::PLAY,
                move |s| {
                    s.queue_action(JobAction::Resume(id));
                },
            )
            .disabled(s.queue_busy),
        );
    } else if job.can_pause && interruptible {
        controls = controls.child(
            icon_button(
                format!("pause-{id}"),
                format!("Pause job #{id}"),
                &icons::PAUSE,
                move |s| {
                    s.queue_action(JobAction::Pause(id));
                },
            )
            .disabled(s.queue_busy),
        );
    }
    if interruptible {
        controls = controls.child(
            icon_button(
                format!("cancel-{id}"),
                format!("Cancel job #{id}"),
                &icons::CLOSE,
                move |s| {
                    if s.cancellable_job(id).is_some() {
                        s.confirm_cancel = Some(id);
                    }
                },
            )
            .disabled(s.queue_busy),
        );
    }
    job_card(s, job, job_content(s, job, Some(controls)))
}

fn metric(label: &'static str, value: String) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .child(muted(label))
        .child(
            text(value)
                .font(type_::TITLE)
                .color(theme().text)
                .truncate(),
        )
}

fn job_card(s: &State, job: &Job, content: El) -> El {
    let body = row()
        .w_full()
        .gap(12.0)
        .items_start()
        .min_w(0.0)
        .child(job_poster(s, job))
        .child(content);
    col()
        .key(format!("job-{}", job.id))
        .w_full()
        .max_w(900.0)
        .padding(12.0)
        .radius(8.0)
        .fill(theme().control_track)
        .child(body)
}

fn history_card(s: &State, job: &Job, selected: bool) -> El {
    let id = job.id;
    let expanded = selected || s.history_expanded.contains(&id);
    let details = if selected {
        button("history-clear-target", "Close details", false, |s| {
            s.actions.history_job = None;
            s.actions.history_target = None;
        })
    } else {
        button(
            format!("job-details-{id}"),
            if expanded { "Hide details" } else { "Details" },
            expanded,
            move |s| {
                if !s.history_expanded.remove(&id) {
                    s.history_expanded.insert(id);
                }
            },
        )
    };
    let mut summary = vec![format!("#{id} · {}", outcome_label(job))];
    if job.elapsed_seconds.is_finite() && job.elapsed_seconds > 0.0 {
        summary.push(format!("Duration {}", clock_text(job.elapsed_seconds)));
    }
    if let Some(finished) = history_timestamp(job.ended_at) {
        summary.push(format!("Finished {finished}"));
    }
    let content = col()
        .grow(1.0)
        .min_w(0.0)
        .self_stretch()
        .gap(5.0)
        .child(job_header(s, job))
        .children(expanded.then(|| history_details(job).key("history-details")))
        .child(el().grow(1.0))
        .child(
            row()
                .key("history-footer")
                .items_center()
                .gap(8.0)
                .child(
                    text(summary.join("   ·   "))
                        .font(type_::LABEL)
                        .color(theme().text_secondary)
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(details.shrink_by(0.0)),
        );
    job_card(s, job, content)
}

fn history_view(s: &State) -> El {
    const DATE: &[time::format_description::FormatItem<'static>] =
        time::macros::format_description!("[year]-[month]-[day]");
    let mut list = col()
        .key("history-list")
        .grow(1.0)
        .min_h(0.0)
        .gap(7.0)
        .scroll(ScrollSpec::default());
    if let Some(job) = &s.actions.history_job {
        list = list.child(history_card(s, job, true));
    }
    if let Some(page) = &s.history.value {
        let query = s.history_query.text.trim().to_lowercase();
        let mut date = None;
        let mut matches = 0;
        for job in page.jobs.iter().filter(|job| {
            s.actions
                .history_job
                .as_ref()
                .is_none_or(|target| target.id != job.id)
                && (s.history_filters.outcome.is_empty() || s.history_filters.outcome == job.status)
                && history_kind_matches(s.history_filters.kind, job)
                && (query.is_empty()
                    || s.job_title(job).to_lowercase().contains(&query)
                    || job.label.to_lowercase().contains(&query)
                    || job.media.as_ref().is_some_and(|media| {
                        [media.input.as_deref(), media.output.as_deref()]
                            .into_iter()
                            .flatten()
                            .any(|path| path.to_lowercase().contains(&query))
                    }))
        }) {
            matches += 1;
            let day = job
                .queued_at
                .filter(|time| *time > 0)
                .and_then(|time| time::OffsetDateTime::from_unix_timestamp(time / 1000).ok())
                .and_then(|time| time.format(DATE).ok())
                .unwrap_or_else(|| "Date unavailable".into());
            if date.as_ref() != Some(&day) {
                list = list.child(heading(&day));
                date = Some(day);
            }
            list = list.child(history_card(s, job, false));
        }
        if matches == 0 {
            list = list.child(muted(if page.next_before_id.is_some() {
                "No matches in the loaded jobs."
            } else {
                "No matching jobs."
            }));
        }
        if let Some(before) = page.next_before_id {
            list = list.child(
                button(
                    format!("history-older-{before}"),
                    if s.history.pending {
                        "Loading older jobs…"
                    } else {
                        "Older jobs"
                    },
                    false,
                    move |s| s.load_history(Some(before)),
                )
                .disabled(s.history.pending)
                .on_visible(move |s: &mut State, visible, tx| {
                    if visible && s.history.error.is_none() && !s.history.pending {
                        s.load_history(Some(before));
                    } else {
                        tx.live_only();
                    }
                }),
            );
        }
    }
    let filter_count = usize::from(!s.history_filters.outcome.is_empty())
        + usize::from(!s.history_filters.kind.is_empty());
    col()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(
                    crate::library::search_field(
                        "history-search",
                        "Find a title or filename",
                        &s.history_query,
                        |s: &mut State| &mut s.history_query,
                    )
                    .grow(1.0)
                    .min_w(0.0),
                )
                .child(button(
                    "history-filters",
                    if filter_count == 0 {
                        "Filters".into()
                    } else {
                        format!("Filters · {filter_count}")
                    },
                    filter_count != 0,
                    |s| s.history_filter_draft = Some(s.history_filters),
                )),
        )
        .child(list)
}

fn history_filter_dialog(s: &State, layer: &mut Vec<El>) {
    let Some(draft) = s.history_filter_draft else {
        return;
    };
    Dialog::new("history-filter-dialog", "History filters")
        .open(true)
        .width(510.0)
        .fit()
        .close_button(false)
        .focus_return("history-filters")
        .on_close(|s: &mut State| s.history_filter_draft = None)
        .child(
            col()
                .padding(16.0)
                .gap(10.0)
                .child(body("Outcome"))
                .child(
                    row().gap(5.0).children(
                        [
                            ("", "All"),
                            ("completed", "Completed"),
                            ("failed", "Failed"),
                            ("cancelled", "Cancelled"),
                        ]
                        .map(|(value, label)| {
                            button(
                                format!("history-outcome-{value}"),
                                label,
                                draft.outcome == value,
                                move |s| {
                                    if let Some(draft) = &mut s.history_filter_draft {
                                        draft.outcome = value;
                                    }
                                },
                            )
                        }),
                    ),
                )
                .child(body("Job type"))
                .child(
                    row().gap(5.0).children(
                        [
                            ("", "All"),
                            ("upload", "Upload"),
                            ("download", "Download"),
                            ("vmaf", "VMAF"),
                            ("encode", "Encode"),
                            ("rip", "Rip"),
                            ("job", "Other"),
                        ]
                        .map(|(value, label)| {
                            button(
                                format!("history-kind-{value}"),
                                label,
                                draft.kind == value,
                                move |s| {
                                    if let Some(draft) = &mut s.history_filter_draft {
                                        draft.kind = value;
                                    }
                                },
                            )
                        }),
                    ),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(button("history-filters-reset", "Reset", false, |s| {
                            s.history_filter_draft = Some(crate::state::HistoryFilters::default());
                        }))
                        .child(el().grow(1.0))
                        .child(button("history-filters-cancel", "Cancel", false, |s| {
                            s.history_filter_draft = None
                        }))
                        .child(button("history-filters-apply", "Apply", true, |s| {
                            if let Some(draft) = s.history_filter_draft.take() {
                                s.history_filters = draft;
                            }
                        })),
                ),
        )
        .build(kit(), layer);
}

fn history_kind_matches(filter: &str, job: &Job) -> bool {
    let action = job_action(job);
    match filter {
        "" => true,
        "job" => !matches!(
            action.as_str(),
            "upload" | "download" | "vmaf" | "encode" | "compress" | "rip"
        ),
        "encode" => matches!(action.as_str(), "encode" | "compress"),
        filter => filter == action,
    }
}

fn outcome_label(job: &Job) -> &str {
    match job.status.as_str() {
        "completed" => "Completed",
        "failed" => "Failed",
        "cancelled" => "Cancelled",
        status => status,
    }
}

fn history_timestamp(millis: Option<i64>) -> Option<String> {
    const STAMP: &[time::format_description::FormatItem<'static>] =
        time::macros::format_description!("[year]-[month]-[day] [hour]:[minute]:[second] UTC");
    millis
        .filter(|time| *time > 0)
        .and_then(|time| time::OffsetDateTime::from_unix_timestamp(time / 1000).ok())
        .and_then(|time| time.format(STAMP).ok())
}

fn history_details(job: &Job) -> El {
    col()
        .gap(5.0)
        .children(history_timestamp(job.queued_at).map(|time| muted(format!("Queued: {time}"))))
        .children(
            job.media
                .iter()
                .flat_map(|media| [("Source", &media.input), ("Output", &media.output)])
                .filter_map(|(label, path)| {
                    path.as_ref().filter(|path| !path.is_empty()).map(|path| {
                        text(format!("{label}: {path}"))
                            .color(theme().text_secondary)
                            .wrap()
                    })
                }),
        )
        .children(
            job.error
                .as_deref()
                .filter(|message| !message.is_empty())
                .map(|message| text(message).color(theme().text).wrap()),
        )
}

fn job_poster(s: &State, job: &Job) -> El {
    let poster = job_folder(job).and_then(|folder| s.queue_posters.get(folder));
    let poster_el = el()
        .size(46.0, 69.0)
        .radius(6.0)
        .fill(theme().bg)
        .a11y_hidden();
    if let Some(poster) = poster {
        poster_el.pixels_fit(poster, SurfaceFit::Fit)
    } else {
        poster_el
            .center()
            .child(muted(if s.job_kind(job) == Kind::Tv {
                "TV"
            } else {
                "Film"
            }))
    }
}

fn job_header(s: &State, job: &Job) -> El {
    let title = s.job_title(job);
    let action_badge = el()
        .px(8.0)
        .h(21.0)
        .items_center()
        .radius(10.5)
        .fill(kit().c.info.bg)
        .child(
            text(job_action(job).to_uppercase())
                .font(type_::LABEL)
                .color(job_accent()),
        );
    let title_el = if let Some((target_title, side, target_kind)) = s.job_target(job) {
        el().key(format!("job-title-{}", job.id))
            .role("button")
            .label(format!("Open {title}"))
            .focusable(true)
            .grow(1.0)
            .min_w(0.0)
            .items_center()
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State| {
                s.open_job_title(target_title.clone(), side, target_kind);
            })
            .child(
                text(title.clone())
                    .font(type_::BODY)
                    .color(job_accent())
                    .truncate(),
            )
    } else {
        body(title.clone()).grow(1.0).min_w(0.0)
    };
    row()
        .w_full()
        .gap(8.0)
        .items_center()
        .min_w(0.0)
        .child(title_el)
        .child(action_badge)
}

fn job_content(s: &State, job: &Job, actions: Option<El>) -> El {
    let percent = job.percent.clamp(0.0, 100.0);
    let phase = job.transfer_phase.as_deref().and_then(transfer_phase_label);
    let percent_el = text(format!("{percent:.1}%"))
        .font(type_::TITLE)
        .color(job_accent());
    let transfer = job
        .media
        .as_ref()
        .and_then(|media| media.kind.as_deref())
        .is_some_and(|kind| kind == "transfer" || kind == "download");
    let byte_progress = (transfer && job.transfer_total_bytes > 0).then(|| {
        muted(format!(
            "{} of {}",
            size(job.bytes.min(job.transfer_total_bytes)),
            size(job.transfer_total_bytes)
        ))
    });
    let mut card = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(job_header(s, job));
    let mut info_line = row().w_full().h(18.0).gap(10.0).items_center();
    if let Some(phase) = phase {
        info_line = info_line.child(muted(phase));
    }
    if let Some(byte_progress) = byte_progress {
        info_line = info_line.child(byte_progress);
    }
    card = card.child(info_line);
    let mut bar = row().grow(1.0).h(4.0).radius(2.0).fill(theme().bg);
    if percent > 0.0 {
        bar = bar
            .child(el().grow(percent as f32).radius(2.0).fill(job_accent()))
            .child(el().grow((100.0 - percent) as f32));
    }
    card = card.child(
        row()
            .w_full()
            .gap(10.0)
            .items_center()
            .child(bar)
            .child(percent_el),
    );
    let remaining = if let Some(seconds) = job.remaining_seconds.filter(|seconds| *seconds > 0.0) {
        clock_text(seconds)
    } else {
        "—".to_owned()
    };
    let (speed_label, speed_value) = if transfer {
        (
            "Rsync rate",
            job.transfer_bytes_per_second
                .filter(|rate| rate.is_finite() && *rate > 0.0)
                .map_or_else(|| "—".into(), |rate| format!("{:.2} MB/s", rate / 1e6)),
        )
    } else {
        (
            "Speed",
            job.speed
                .as_deref()
                .map(str::trim)
                .filter(|speed| !speed.is_empty())
                .map_or_else(
                    || "—".into(),
                    |speed| {
                        if speed.ends_with('×') || speed.ends_with('x') {
                            speed.to_owned()
                        } else {
                            format!("{speed}×")
                        }
                    },
                ),
        )
    };
    let stats = row()
        .w_full()
        .gap(14.0)
        .items_center()
        .child(metric("Elapsed", clock_text(job.elapsed_seconds)))
        .child(metric("Est. remaining", remaining))
        .child(metric(speed_label, speed_value))
        .children(actions);
    card = card.child(stats);
    if let Some(error) = &job.error {
        card = card.child(body(error));
    }
    card
}

pub fn job_action(job: &Job) -> String {
    match job.media.as_ref().and_then(|media| media.kind.as_deref()) {
        Some("download") => "download".into(),
        Some("transfer") => "upload".into(),
        Some("vmaf") => "vmaf".into(),
        _ => job
            .label
            .split(" · ")
            .next()
            .unwrap_or("job")
            .to_lowercase(),
    }
}

pub fn transfer_phase_label(phase: &str) -> Option<&'static str> {
    match phase {
        "checking" => Some("Checking destination"),
        "starting" => Some("Starting rsync"),
        "resuming" => Some("Resuming transfer"),
        "verifying" => Some("Verifying checksum"),
        "publishing" => Some("Publishing file"),
        _ => None,
    }
}

fn clock_text(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    let hours = total / 3600;
    let minutes = total / 60 % 60;
    let secs = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes:02}:{secs:02}")
    }
}

fn job_type_icon(job: &Job) -> &'static Icon {
    match job.media.as_ref().and_then(|media| media.kind.as_deref()) {
        Some("download") => &icons::DOWNLOAD,
        Some("transfer") => &icons::UPLOAD,
        Some("vmaf") => &icons::ACTIVITY,
        _ if job
            .media
            .as_ref()
            .and_then(|media| media.input.as_deref())
            .is_some() =>
        {
            &icons::FILM
        }
        _ => &icons::DISC,
    }
}

pub fn job_ring(_s: &State, job: &Job, size: f32) -> El {
    let percent = job.percent.clamp(0.0, 100.0);
    let paused = job.status == "paused";
    let color = if paused {
        rune::oklch(0.78, 0.12, 75.0)
    } else {
        job_accent()
    };
    let center = size / 2.0;
    let radius = (size / 2.0 - 2.5).max(1.0);
    let width = (size * 0.11).clamp(2.0, 3.5);
    let track_arc = Path::arc([center, center], radius, 0.0, TAU);
    let track =
        Shape::new().stroke_path(&track_arc, width, LineCap::Round, Color::WHITE.alpha(0.12));
    let mut ring = el()
        .size(size, size)
        .role("progressbar")
        .label(format!("{} · {:.0}%", job_action(job), percent))
        .range_value(percent, 0.0, 100.0)
        .child(canvas(track).size(size, size).absolute(0.0, 0.0));
    if percent > 0.0 {
        let arc = Path::arc(
            [center, center],
            radius,
            -FRAC_PI_2,
            -FRAC_PI_2 + TAU * (percent as f32 / 100.0).min(1.0),
        );
        let fill = Shape::new().stroke_path(&arc, width, LineCap::Round, color);
        ring = ring.child(canvas(fill).size(size, size).absolute(0.0, 0.0));
    }
    let inner_size = (size - 9.0).max(16.0);
    let inner = if job.can_pause
        && !job.cleaning_up
        && matches!(job.status.as_str(), "running" | "queued" | "paused")
    {
        let id = job.id;
        let (icon, label) = if paused {
            (&icons::PLAY, "Resume job")
        } else {
            (&icons::PAUSE, "Pause job")
        };
        interactive(
            el().key(format!("job-action-{id}"))
                .role("button")
                .label(format!("{label} #{id}"))
                .focusable(true)
                .size(inner_size, inner_size)
                .center()
                .radius(inner_size / 2.0)
                .fill(theme().bg)
                .on_press(move |s: &mut State| {
                    if paused {
                        s.queue_action(JobAction::Resume(id));
                    } else {
                        s.queue_action(JobAction::Pause(id));
                    }
                })
                .child(glyph(icon, inner_size * 0.55, color)),
        )
    } else {
        el().size(inner_size, inner_size).center().child(glyph(
            job_type_icon(job),
            inner_size * 0.52,
            theme().text_secondary,
        ))
    };
    ring.child(
        el().size(size, size)
            .absolute(0.0, 0.0)
            .center()
            .child(inner),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_time_shows_minutes_and_hours_as_needed() {
        assert_eq!(clock_text(9.0), "00:09");
        assert_eq!(clock_text(65.0), "01:05");
        assert_eq!(clock_text(3725.0), "1:02:05");
        assert_eq!(
            transfer_phase_label("verifying"),
            Some("Verifying checksum")
        );
    }
}
