use rune::Icon;

pub static LIBRARY: Icon = Icon {
    name: "mm-library",
    view: 24.0,
    body: r#"<rect x="3" y="4" width="7" height="7" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.8"/><rect x="14" y="4" width="7" height="7" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.8"/><rect x="3" y="13" width="7" height="7" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.8"/><rect x="14" y="13" width="7" height="7" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.8"/>"#,
};

pub static QUEUE: Icon = Icon {
    name: "mm-queue",
    view: 24.0,
    body: r#"<path d="M9 6h12M9 12h12M9 18h12M3.5 6h.01M3.5 12h.01M3.5 18h.01" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};

pub static PAUSE: Icon = Icon {
    name: "mm-pause",
    view: 24.0,
    body: r#"<rect x="6" y="4.5" width="4" height="15" rx="1" fill="currentColor"/><rect x="14" y="4.5" width="4" height="15" rx="1" fill="currentColor"/>"#,
};

pub static PLAY: Icon = Icon {
    name: "mm-play",
    view: 24.0,
    body: r#"<path d="M7 4.5v15l13-7.5z" fill="currentColor" stroke="currentColor" stroke-width="1" stroke-linejoin="round"/>"#,
};

pub static CLOSE: Icon = Icon {
    name: "mm-close",
    view: 24.0,
    body: r#"<path d="M6 6l12 12M18 6L6 18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};

pub static ARROW_LEFT: Icon = Icon {
    name: "mm-arrow-left",
    view: 24.0,
    body: r#"<path d="M19 12H5m6-6-6 6 6 6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static ARROW_RIGHT: Icon = Icon {
    name: "mm-arrow-right",
    view: 24.0,
    body: r#"<path d="M5 12h14m-6-6 6 6-6 6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static EXTERNAL_LINK: Icon = Icon {
    name: "mm-external-link",
    view: 24.0,
    body: r#"<path d="M13 5h6v6m0-6-9 9m8-1v6H5V6h6" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static PENCIL: Icon = Icon {
    name: "mm-pencil",
    view: 24.0,
    body: r#"<path d="m14 6 4 4M5 19l4-.8L20 7l-4-4L5 14l-1 5z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static SEARCH: Icon = Icon {
    name: "mm-search",
    view: 24.0,
    body: r#"<circle cx="10.5" cy="10.5" r="6.5" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M20 20l-4.5-4.5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/>"#,
};

pub static CHEVRON_RIGHT: Icon = Icon {
    name: "mm-chevron-right",
    view: 24.0,
    body: r#"<path d="M9 5l7 7-7 7" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static CHEVRON_DOWN: Icon = Icon {
    name: "mm-chevron-down",
    view: 24.0,
    body: r#"<path d="m6 9 6 6 6-6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static DOCUMENT: Icon = Icon {
    name: "mm-document",
    view: 24.0,
    body: r#"<path d="M6 3h8l4 4v14H6zM14 3v5h4M9 12h6m-6 4h6" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static LAYERS: Icon = Icon {
    name: "mm-layers",
    view: 24.0,
    body: r#"<path d="m3 7 9-4 9 4-9 4-9-4Zm0 5 9 4 9-4M3 17l9 4 9-4" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static CLOCK: Icon = Icon {
    name: "mm-clock",
    view: 24.0,
    body: r#"<circle cx="12" cy="12" r="8.5" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M12 7.5V12l3 2" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static SLIDERS: Icon = Icon {
    name: "mm-sliders",
    view: 24.0,
    body: r#"<path d="M4 6h6m4 0h6M4 12h11m4 0h1M4 18h2m4 0h10M10 3v6m5 0v6m-9 0v6" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"/>"#,
};

pub static ARROW_UP: Icon = Icon {
    name: "mm-arrow-up",
    view: 24.0,
    body: r#"<path d="M12 19V5m-6 6 6-6 6 6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static ARROW_DOWN: Icon = Icon {
    name: "mm-arrow-down",
    view: 24.0,
    body: r#"<path d="M12 5v14m-6-6 6 6 6-6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static GRIP: Icon = Icon {
    name: "mm-grip",
    view: 24.0,
    body: r#"<path d="M9 5h.01M15 5h.01M9 12h.01M15 12h.01M9 19h.01M15 19h.01" fill="none" stroke="currentColor" stroke-width="3.5" stroke-linecap="round"/>"#,
};

pub static REFRESH: Icon = Icon {
    name: "mm-refresh",
    view: 24.0,
    body: r#"<path d="M20 11a8 8 0 0 0-15-3M4 4v4h4M4 13a8 8 0 0 0 15 3m1-4v4h-4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static CHECK: Icon = Icon {
    name: "mm-check",
    view: 24.0,
    body: r#"<path d="m5 12 4.5 4.5L19 7" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static FILM: Icon = Icon {
    name: "mm-film",
    view: 24.0,
    body: r#"<rect x="3" y="4" width="18" height="16" rx="2" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M7 4v16M17 4v16M3 9h4M3 15h4M17 9h4M17 15h4" fill="none" stroke="currentColor" stroke-width="1.8"/>"#,
};

pub static TV: Icon = Icon {
    name: "mm-tv",
    view: 24.0,
    body: r#"<rect x="3" y="5" width="18" height="12" rx="2" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M8 21h8M12 17v4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/>"#,
};

pub static LOCAL: Icon = Icon {
    name: "mm-local",
    view: 24.0,
    body: r#"<rect x="3" y="5" width="18" height="14" rx="2" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M7 15h.01M11 15h.01M7 9h10" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};

pub static REMOTE: Icon = Icon {
    name: "mm-remote",
    view: 24.0,
    body: r#"<rect x="4" y="4" width="16" height="6" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.8"/><rect x="4" y="14" width="16" height="6" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M8 7h.01M8 17h.01" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};

pub static UPLOAD: Icon = Icon {
    name: "mm-upload",
    view: 24.0,
    body: r#"<path d="M12 16V4m-5 5 5-5 5 5M4 20h16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static DOWNLOAD: Icon = Icon {
    name: "mm-download",
    view: 24.0,
    body: r#"<path d="M12 4v12m-5-5 5 5 5-5M4 20h16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static ACTIVITY: Icon = Icon {
    name: "mm-activity",
    view: 24.0,
    body: r#"<path d="M3 12h4l2.5-7 5 14 2.5-7h4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static MORE_HORIZONTAL: Icon = Icon {
    name: "mm-more-horizontal",
    view: 24.0,
    body: r#"<circle cx="5" cy="12" r="1.6" fill="currentColor"/><circle cx="12" cy="12" r="1.6" fill="currentColor"/><circle cx="19" cy="12" r="1.6" fill="currentColor"/>"#,
};

pub static TRASH: Icon = Icon {
    name: "mm-trash",
    view: 24.0,
    body: r#"<path d="M4 7h16m-10 4v6m4-6v6M6 7l1 13h10l1-13M9 7V4h6v3" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static FOLDER: Icon = Icon {
    name: "mm-folder",
    view: 24.0,
    body: r#"<path d="M3 6.5h6l2 2h10v10a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 18.5z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static DISC: Icon = Icon {
    name: "mm-disc",
    view: 24.0,
    body: r#"<circle cx="12" cy="12" r="9" fill="none" stroke="currentColor" stroke-width="1.8"/><circle cx="12" cy="12" r="2.5" fill="none" stroke="currentColor" stroke-width="1.8"/>"#,
};
