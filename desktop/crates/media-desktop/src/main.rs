#![forbid(unsafe_code)]

mod library;
mod player;
mod posters;
mod project;
mod state;
mod view;

use rune::AppSpec;
use state::State;

fn main() {
    rune::run(AppSpec {
        min_size: Some((830.0, 470.0)),
        setup: Some(State::setup),
        poll: Some(State::poll),
        scenes: &[
            ("library", |state| state.fixture(false)),
            ("project", State::fixture_project),
            ("file-info", |state| {
                state.fixture_project();
                if let Some(file) = state
                    .detail
                    .value
                    .as_ref()
                    .and_then(|detail| detail.files.first())
                    .and_then(|file| file.local.clone())
                {
                    state.inspect(
                        "Main feature · CRF 18".into(),
                        media_client::Side::Local,
                        file,
                    );
                }
            }),
            ("queue", |state| state.fixture(true)),
        ],
        ..AppSpec::new("Media Manager", (1280.0, 800.0), State::new, view::app)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use media_client::{Side, Tree};
    use rune::{Env, Runtime};

    fn demo(queue: bool) -> Runtime<State> {
        let mut state = State::new();
        state.fixture(queue);
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut app = Runtime::new(state, view::app, (960.0, 600.0), env);
        app.frame(0.0);
        app
    }

    fn click(app: &mut Runtime<State>, key: &str) {
        let (x, y) = app
            .find(key)
            .unwrap_or_else(|| panic!("{key} is not visible"));
        app.pointer_down(x, y);
        app.pointer_up(x, y);
        app.frame(1.0 / 60.0);
    }

    #[test]
    fn library_and_queue_switch_through_the_toolbar() {
        let mut app = demo(false);
        for (key, queue_open) in [("queue", true), ("library", false)] {
            click(&mut app, key);
            assert_eq!(app.state.queue_open, queue_open);
        }
        assert!(app.state.project.is_none());
    }

    #[test]
    fn both_shelves_are_visible_and_project_version_is_independent() {
        let mut app = demo(false);
        assert_eq!(app.state.tree, Tree::Compressed);
        assert!(app.find("title-Local drive-Example Movie (1976)").is_some());
        assert!(app.find("title-Jellyfin-Example Movie (1976)").is_some());
        click(&mut app, "raw");
        assert_eq!(app.state.tree, Tree::Raw);
        click(&mut app, "title-Jellyfin-Example Movie (1976)");
        let project = app.state.project.as_ref().unwrap();
        assert_eq!(project.side, Side::Remote);
        assert_eq!(project.tree, Tree::Raw);
        click(&mut app, "compressed");
        assert_eq!(app.state.project.as_ref().unwrap().tree, Tree::Compressed);
        click(&mut app, "back-library");
        assert_eq!(app.state.tree, Tree::Raw);
        assert!(app.state.project.is_none());
    }

    #[test]
    fn file_info_opens_for_a_specific_copy_and_closes_to_the_project() {
        let mut state = State::new();
        state.fixture_project();
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut app = Runtime::new(state, view::app, (1000.0, 760.0), env);
        app.frame(0.0);
        click(&mut app, "info-local");
        let info = app.state.inspection.as_ref().unwrap();
        assert_eq!(info.side, Side::Local);
        assert_eq!(info.copy.revision, "demo");
        click(&mut app, "close-file-info");
        assert!(app.state.inspection.is_none());
        assert!(app.state.project.is_some());
        click(&mut app, "info-local");
        assert!(app.state.inspection.is_some());
        click(&mut app, "back-library");
        assert!(app.state.inspection.is_none());
        assert!(app.state.project.is_none());
    }

    #[test]
    fn cancel_requires_a_separate_confirmation() {
        let mut app = demo(true);
        click(&mut app, "cancel");
        assert_eq!(app.state.confirm_cancel, Some(217));
        assert!(!app.state.queue_busy);
        click(&mut app, "keep-job");
        assert!(app.state.confirm_cancel.is_none());
    }
}
