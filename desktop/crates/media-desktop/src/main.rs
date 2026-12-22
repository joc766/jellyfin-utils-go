#![forbid(unsafe_code)]

mod player;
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
    use rune::{Env, Runtime};

    #[test]
    fn library_and_queue_switch_through_the_toolbar() {
        let mut state = State::new();
        state.fixture(false);
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut app = Runtime::new(state, view::app, (960.0, 600.0), env);
        for (key, queue_open) in [("queue", true), ("library", false)] {
            app.frame(0.0);
            let (x, y) = app.find(key).expect("toolbar control");
            app.pointer_down(x, y);
            app.pointer_up(x, y);
            app.frame(1.0 / 60.0);
            assert_eq!(app.state.queue_open, queue_open);
        }
        assert!(app.state.folder.is_some());
    }
}
