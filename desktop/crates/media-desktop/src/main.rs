#![forbid(unsafe_code)]

mod player;
mod posters;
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
        let (x, y) = app.find(key).expect("visible control");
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
        assert!(app.state.folder.is_some());
    }

    #[test]
    fn location_tabs_keep_the_selected_version_but_clear_the_old_title() {
        let mut app = demo(false);
        assert_eq!(app.state.tree, Tree::Compressed);
        click(&mut app, "raw");
        assert_eq!(app.state.tree, Tree::Raw);
        assert!(app.state.folder.is_some());
        click(&mut app, "remote");
        assert_eq!(app.state.side, Side::Remote);
        assert_eq!(app.state.tree, Tree::Raw);
        assert!(app.state.folder.is_none());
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
