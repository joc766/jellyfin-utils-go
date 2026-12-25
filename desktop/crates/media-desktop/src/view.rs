use std::sync::{Arc, OnceLock};

use media_client::{Job, JobAction, Kind};
use rune::tok::{self, Theme, type_};
use rune::{
    Chord, ChordKey, ChordMod, Color, Cursor, Curve, Cx, Easing, El, Icon, Key, KeyEvent,
    ScrollSpec, SurfaceFit, SwipeEdge, Transition, Tx, col, el, row, text,
};
use rune_kit_core::sortable::{SortableItem, SortableList, watch_scroll_viewport};
use rune_kit_core::{
    Badge, Button, ButtonVariant, ControlSize, Dialog, Drawer, IconButton, IconButtonVariant, Kit,
    Loader, PaletteSeed, Progress, ProgressCircle, SegmentedControl, SegmentedLook, Select,
    SelectAppearance,
};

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

pub fn segmented_kit() -> &'static Kit {
    static RAW: OnceLock<Kit> = OnceLock::new();
    RAW.get_or_init(|| {
        let mut k = kit().clone();
        k.c.pressed = Color::TRANSPARENT;
        k
    })
}

pub fn segmented_control<S: AsRef<str>>(labels: &[S], selected: Option<usize>) -> SegmentedControl {
    let base = SegmentedLook::kit(kit());
    let mut control = SegmentedControl::new(labels, selected).look(SegmentedLook {
        hover_fill: Color::TRANSPARENT,
        active_ink: base.inactive_ink,
        ..base
    });
    if let Some(index) = selected {
        control = control.segment_active_tint(index, base.indicator_fill, base.active_ink);
    }
    control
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

pub fn mobile_header(_s: &State) -> El {
    row()
        .key("mobile-header")
        .w_full()
        .h(44.0)
        .px(8.0)
        .gap(8.0)
        .items_center()
        .child(icon_button(
            "open-navigation",
            "Open navigation",
            &rune_kit_core::shell::SIDEBAR,
            |s| drop(s.navigation.open()),
        ))
        .child(muted("Media Manager"))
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

pub fn button(
    key: impl Into<String>,
    label: impl Into<String>,
    selected: bool,
    action: impl Fn(&mut State) + 'static,
) -> El {
    let key = key.into();
    Button::new(label)
        .variant(if selected {
            ButtonVariant::Submit
        } else {
            ButtonVariant::Neutral
        })
        .on_press(action)
        .build(kit())
        .key(key)
}

pub fn icon_button(
    key: impl Into<String>,
    label: impl Into<String>,
    icon: &'static Icon,
    action: impl Fn(&mut State) + 'static,
) -> El {
    let key = key.into();
    icon_button_box(label, icon)
        .on_press(action)
        .build(kit())
        .key(key)
}

pub(crate) fn icon_button_box(label: impl Into<String>, icon: &'static Icon) -> IconButton {
    let label = label.into();
    IconButton::new(icon)
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Regular)
        .label(label.clone())
        .help(label)
}

pub fn icon_text_button(
    key: impl Into<String>,
    label: impl Into<String>,
    icon: &'static Icon,
    selected: bool,
    action: impl Fn(&mut State) + 'static,
) -> El {
    let key = key.into();
    Button::new(label)
        .variant(if selected {
            ButtonVariant::Submit
        } else {
            ButtonVariant::Neutral
        })
        .icon(icon)
        .on_press(action)
        .build(kit())
        .key(key)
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
        return Some(
            row()
                .gap(6.0)
                .items_center()
                .child(
                    Loader::new()
                        .size(14.0)
                        .color(theme().text_secondary)
                        .build(kit()),
                )
                .child(muted(format!("Loading {label}…"))),
        );
    }
    if state.stale {
        return Some(muted(if state.pending {
            format!("Showing last result · refreshing {label}")
        } else {
            format!("Showing last known {label}")
        }));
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
                .fill(if s.sidebar_collapsed {
                    theme().bg
                } else {
                    kit().c.layer_01
                })
                .child(
                    IconButton::new(&rune_kit_core::shell::SIDEBAR)
                        .variant(IconButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .label(toggle)
                        .help(toggle)
                        .shortcut("cmd+b")
                        .expanded(!s.sidebar_collapsed)
                        .on_press(State::toggle_sidebar)
                        .build(kit())
                        .key("toggle-sidebar")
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
        .children(cfg!(target_arch = "wasm32").then(|| {
            icon_button(
                "toggle-sidebar",
                if collapsed {
                    "Expand sidebar"
                } else {
                    "Collapse sidebar"
                },
                &rune_kit_core::shell::SIDEBAR,
                State::toggle_sidebar,
            )
        }))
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
        .child(connection_indicator(s, collapsed))
}

fn connection_indicator(s: &State, collapsed: bool) -> El {
    let status = s.connection_status();
    let color = match status {
        "Connected" => Color::srgb(0x74c9a6),
        "Reconnecting" | "Degraded" => Color::srgb(0xe7b66e),
        "Disconnected" => Color::srgb(0xe58b8b),
        _ => kit().c.text_muted,
    };
    let help = s.connection_error.as_deref().unwrap_or(status);
    let indicator = row()
        .key("server-connection")
        .role("status")
        .label(status)
        .help(help)
        .h(24.0)
        .items_center()
        .child(el().w(7.0).h(7.0).radius(4.0).fill(color).a11y_hidden());
    if collapsed {
        indicator.center()
    } else {
        indicator.px(8.0).gap(8.0).child(muted(status))
    }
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

fn navigate_library_from_drawer(s: &mut State) {
    s.open_library();
    drop(s.navigation.close());
}

fn navigate_queue_from_drawer(s: &mut State) {
    s.open_queue();
    drop(s.navigation.close());
}

fn navigation_drawer(s: &State) -> Drawer {
    let active = s.jobs.value.as_ref().map_or(0, |page| {
        page.jobs.iter().filter(|job| !job.finished).count()
    });
    Drawer::new("navigation", &s.navigation)
        .edge(SwipeEdge::Left)
        .width(280.0)
        .edge_width(24.0)
        .pointer_edge_drag(true)
        .title("Media Manager")
        .close_button(true)
        .close_label("Close navigation")
        .bind(|s: &mut State| &mut s.navigation)
        .child(
            sidebar_button(
                false,
                "library",
                "Library",
                &icons::LIBRARY,
                !s.queue_open,
                navigate_library_from_drawer,
            )
            .h(48.0),
        )
        .child(
            sidebar_button(
                false,
                "queue",
                format!("Queue · {active}"),
                &icons::QUEUE,
                s.queue_open,
                navigate_queue_from_drawer,
            )
            .h(48.0),
        )
        .footer(
            col()
                .w_full()
                .grow(1.0)
                .gap(10.0)
                .child(sidebar_web_link(false))
                .child(connection_indicator(s, false)),
        )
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
        if s.queue_open || s.has_preview() || s.project.is_some() {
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
    let window_size = cx.window_size();
    let compact = window_size.0 < 700.0;
    let [safe_top, safe_right, safe_bottom, safe_left] = cx.safe_area();
    let leading_inset = if cfg!(target_os = "macos") {
        chrome.leading.max(70.0)
    } else {
        chrome.leading
    };
    let mut layer = Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    let preview = s.preview.as_ref().map(crate::project::player);
    #[cfg(target_arch = "wasm32")]
    let preview = None;
    let content = if s.queue_open {
        queue(s, compact)
    } else if let Some(preview) = preview {
        preview
    } else if let Some(project) = &s.project {
        crate::project::workspace(s, project, compact, &mut layer)
    } else {
        crate::library::page(s, compact, &mut layer)
    };
    let running = s.running_job();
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
        .padding(if compact { 10.0 } else { 20.0 })
        .gap(14.0)
        .children(
            s.connection_error
                .as_ref()
                .map(|error| muted(format!("Could not connect: {error}")).key("connection-error")),
        )
        .child(content);
    let current_job = running.filter(|_| !s.queue_open);
    if let Some(job) = current_job {
        let bar = current_job_bar(s, job, waiting, compact);
        // On the library page the bar floats over the scrolling content; on a
        // project page it stays in the layout so it does not cover file controls.
        main = main.child(if s.project.is_none() {
            bar.pin(Some(10.0), None, Some(10.0), Some(10.0))
        } else {
            bar.w_full()
        });
    }
    let toast_inset = if current_job.is_some() { 118.0 } else { 48.0 };
    layer.extend(actions::notifications(s, toast_inset));
    actions::render_dialogs(s, compact, window_size.0, &mut layer);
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
        .on_menu_shortcut(shortcuts);
    let mut root = if compact {
        root.child(main)
    } else {
        root.children((!cfg!(target_arch = "wasm32")).then(|| titlebar(s, leading_inset)))
            .child(
                row()
                    .w_full()
                    .min_h(0.0)
                    .grow(1.0)
                    .child(sidebar(s))
                    .child(main),
            )
    };
    // Keep the safe-area bands outside the dialog layer. In an iOS PWA the
    // status bar samples whatever is underneath it; a full-window scrim makes
    // that strip look blurred or dimmed when a dialog opens.
    if compact {
        let drawer = navigation_drawer(s);
        root = drawer.attach_edge_swipe(root, cx);
        drawer.build(kit(), cx, &mut layer);
    }
    col()
        .key("window-shell")
        .w_full()
        .h_full()
        .fill(theme().bg)
        .pt(chrome.top.max(safe_top) + if s.standalone_pwa { 12.0 } else { 0.0 })
        .pr(safe_right)
        .pb(safe_bottom)
        .pl(safe_left)
        .child(rune_kit_core::root(root, layer).grow(1.0).min_h(0.0))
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
                .gap(8.0)
                .items_center()
                .child(
                    Button::new("Keep job")
                        .variant(ButtonVariant::Neutral)
                        .on_press(|s: &mut State| s.confirm_cancel = None)
                        .build(kit())
                        .key("keep-job"),
                )
                .child(
                    Button::new("Confirm cancellation")
                        .variant(ButtonVariant::Danger)
                        .on_press(move |s: &mut State| {
                            s.confirm_job_cancellation(id);
                        })
                        .build(kit())
                        .key("confirm-cancel"),
                ),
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

fn current_job_bar(s: &State, job: &Job, waiting: usize, compact: bool) -> El {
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
    let progress_bar = |width: Option<f32>| {
        let mut bar = row().h(4.0).radius(2.0).fill(theme().control_track);
        bar = match width {
            Some(width) => bar.w(width),
            None => bar.w_full(),
        };
        if percent > 0.0 {
            bar = bar
                .child(el().grow(percent as f32).radius(2.0).fill(accent))
                .child(el().grow((100.0 - percent) as f32));
        }
        bar
    };
    let open_queue = |s: &mut State, tx: &mut Tx| {
        s.open_queue();
        tx.instant();
    };
    // Preserve the accent gradient but blend its stops against the opaque page
    // background so overlaid content cannot show through.
    let bar_start = theme().bg.mix(accent, 0.22);
    let bar_end = theme().bg.mix(accent, 0.07);
    if compact {
        let detail = match &remaining {
            Some(remaining) => format!("{detail} · {remaining}"),
            None => detail,
        };
        return interactive(
            col()
                .key("current-job-bar")
                .transition(Transition::none())
                .role("button")
                .label("Current job · Open queue")
                .focusable(true)
                .padding(10.0)
                .gap(7.0)
                .radius(10.0)
                .linear_gradient(0.0, [(0.0, bar_start), (1.0, bar_end)])
                .border(1.0, accent.alpha(0.30))
                .child(
                    row()
                        .w_full()
                        .gap(10.0)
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
                        .child(
                            text(format!("{percent:.0}%"))
                                .font(type_::TITLE)
                                .color(accent),
                        )
                        .child(glyph(&icons::CHEVRON_RIGHT, 16.0, theme().text_secondary)),
                )
                .child(progress_bar(None)),
        )
        .on_press(open_queue);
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
        .child(progress_bar(Some(200.0)))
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
            .px(14.0)
            .h(56.0)
            .radius(10.0)
            .linear_gradient(0.0, [(0.0, bar_start), (1.0, bar_end)])
            .border(1.0, accent.alpha(0.30)),
    )
    .on_press(open_queue)
}

fn queue(s: &State, compact: bool) -> El {
    let load = if s.history_open { &s.history } else { &s.jobs };
    let mut content = col()
        .w_full()
        .gap(10.0)
        .pb(12.0)
        .children(compact.then(|| mobile_header(s)))
        .child(heading("Queue"))
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(
                    segmented_control(&["Active", "History"], Some(usize::from(s.history_open)))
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
                        .build(segmented_kit())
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
        content = content.child(status);
    }
    if s.history_open {
        content = content.child(history_view(s));
    } else {
        if let Some(error) = &s.queue_error {
            content = content.child(body(error));
        }
        if s.queue_busy && s.pending_queue_order.is_none() {
            content = content.child(muted("Updating queue…"));
        }
        let mut list = col().w_full().gap(5.0);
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
        content = content.child(list);
    }
    let scroll = col()
        .key(JOB_LIST)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(content);
    col()
        .key("queue-page")
        .transition(Transition::none())
        .instant_changes()
        .grow(1.0)
        .min_h(0.0)
        .child(watch_scroll_viewport(scroll, WAITING_LIST))
}

fn waiting_item(s: &State, job: &Job, waiting: &Arc<[u64]>) -> SortableItem {
    let id = job.id;
    let title = s.job_title(job);
    let card = queue_row(s, job, waiting);
    if waiting.len() < 2 {
        return SortableItem::new(id.to_string(), title, card).draggable(false);
    }
    let card = card.pl(44.0);
    if s.jobs.stale || s.jobs.error.is_some() || job.cleaning_up {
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
    if s.jobs.stale
        || s.jobs.error.is_some()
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
                    icon_button_box(format!("{label} #{id}"), icon)
                        .disabled(s.queue_busy)
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            move_waiting_job(s, &waiting, i, other, tx);
                        })
                        .build(kit())
                        .key(format!("{key}-{id}")),
                );
            }
        }
    }
    if job.status == "paused" {
        controls = controls.child(
            icon_button_box(format!("Resume job #{id}"), &icons::PLAY)
                .disabled(s.queue_busy)
                .on_press(move |s: &mut State| {
                    s.queue_action(JobAction::Resume(id));
                })
                .build(kit())
                .key(format!("resume-{id}")),
        );
    } else if job.can_pause && interruptible {
        controls = controls.child(
            icon_button_box(format!("Pause job #{id}"), &icons::PAUSE)
                .disabled(s.queue_busy)
                .on_press(move |s: &mut State| {
                    s.queue_action(JobAction::Pause(id));
                })
                .build(kit())
                .key(format!("pause-{id}")),
        );
    }
    if interruptible {
        let id = job.id;
        controls = controls.child(
            IconButton::new(&icons::CLOSE)
                .variant(IconButtonVariant::GhostDanger)
                .control_size(ControlSize::Regular)
                .label(format!("Cancel job #{id}"))
                .help(format!("Cancel job #{id}"))
                .disabled(s.queue_busy)
                .on_press(move |s: &mut State| {
                    if s.cancellable_job(id).is_some() {
                        s.confirm_cancel = Some(id);
                    }
                })
                .build(kit())
                .key(format!("cancel-{id}")),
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
    let mut list = col().key("history-list").w_full().gap(7.0);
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
                Button::new(if s.history.pending {
                    "Loading older jobs…"
                } else {
                    "Older jobs"
                })
                .variant(ButtonVariant::Neutral)
                .disabled(s.history.pending)
                .on_press(move |s: &mut State| s.load_history(Some(before)))
                .build(kit())
                .key(format!("history-older-{before}"))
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
        .w_full()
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
                        false,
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
    const OUTCOMES: [(&str, &str); 4] = [
        ("", "All"),
        ("completed", "Completed"),
        ("failed", "Failed"),
        ("cancelled", "Cancelled"),
    ];
    const KINDS: [(&str, &str); 7] = [
        ("", "All"),
        ("upload", "Upload"),
        ("download", "Download"),
        ("vmaf", "VMAF"),
        ("encode", "Encode"),
        ("rip", "Rip"),
        ("job", "Other"),
    ];
    let outcome_labels = OUTCOMES.map(|(_, label)| label);
    let outcome_index = OUTCOMES
        .iter()
        .position(|(value, _)| *value == draft.outcome)
        .unwrap_or(0);
    let mut outcome = segmented_control(&outcome_labels, Some(outcome_index))
        .key("history-outcome")
        .label("Outcome")
        .fit()
        .on_pick(|s: &mut State, index, _| {
            if let Some(draft) = &mut s.history_filter_draft {
                draft.outcome = OUTCOMES[index].0;
            }
        });
    for (index, (value, _)) in OUTCOMES.iter().enumerate() {
        outcome = outcome.segment_key(index, format!("history-outcome-{value}"));
    }
    let outcome = outcome.build(segmented_kit());

    let kind_labels = KINDS.map(|(_, label)| label);
    let current_kind = KINDS
        .iter()
        .find(|(value, _)| *value == draft.kind)
        .map_or("All", |(_, label)| *label);
    let kind = Select::new("history-kind", &kind_labels)
        .label("Job type")
        .current(Some(current_kind))
        .appearance(SelectAppearance::Field)
        .width(210.0)
        .open_state(&s.history_kind_picker, |s: &mut State| {
            &mut s.history_kind_picker
        })
        .on_choose(|s: &mut State, value: &str, _| {
            if let Some(draft) = &mut s.history_filter_draft
                && let Some((id, _)) = KINDS.iter().find(|(_, label)| *label == value)
            {
                draft.kind = id;
            }
        })
        .build(kit(), layer);

    Dialog::new("history-filter-dialog", "History filters")
        .open(true)
        .width(510.0)
        .fit()
        .close_button(false)
        .focus_return("history-filters")
        .on_close(|s: &mut State| s.history_filter_draft = None)
        .child(
            col()
                .key("history-filter-body")
                .padding(16.0)
                .gap(14.0)
                .child(col().gap(7.0).child(body("Outcome")).child(outcome))
                .child(col().gap(7.0).child(body("Job type")).child(kind))
                .child(
                    row()
                        .key("history-filter-actions")
                        .gap(8.0)
                        .items_center()
                        .child(
                            Button::new("Reset")
                                .variant(ButtonVariant::Ghost)
                                .on_press(|s: &mut State| {
                                    s.history_filter_draft =
                                        Some(crate::state::HistoryFilters::default());
                                })
                                .build(kit())
                                .key("history-filters-reset"),
                        )
                        .child(el().grow(1.0))
                        .child(
                            Button::new("Cancel")
                                .variant(ButtonVariant::Neutral)
                                .on_press(|s: &mut State| s.history_filter_draft = None)
                                .build(kit())
                                .key("history-filters-cancel"),
                        )
                        .child(
                            Button::new("Apply")
                                .variant(ButtonVariant::Submit)
                                .on_press(|s: &mut State| {
                                    if let Some(draft) = s.history_filter_draft.take() {
                                        s.history_filters = draft;
                                    }
                                })
                                .build(kit())
                                .key("history-filters-apply"),
                        ),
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
    let bar = Progress::new(Some((percent / 100.0) as f32))
        .height(4.0)
        .color(job_accent())
        .track_color(theme().bg)
        .build(kit())
        .label(job_action(job))
        .key(format!("job-progress-{}", job.id));
    card = card.child(
        row()
            .key("job-progress-row")
            .w_full()
            .gap(10.0)
            .items_center()
            .child(el().grow(1.0).min_w(0.0).child(bar))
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
        .flex_wrap()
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
    let width = (size * 0.11).clamp(2.0, 3.5);
    let track = ProgressCircle::new((percent / 100.0) as f32)
        .size(size)
        .thickness(width)
        .color(color)
        .track_color(Color::WHITE.alpha(0.12))
        .label(format!("{} · {:.0}%", job_action(job), percent))
        .build(kit());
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
                .help(format!("{label} #{id}"))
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
    el().size(size, size)
        .key(format!("job-ring-{}", job.id))
        .child(track)
        .child(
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
