use std::time::Duration;
use web_time::Instant;

use media_client::Side;
use rune::{Player, PlayerState, Tx, Waker};

const SAMPLE_SECONDS: f64 = 12.0;

enum Phase {
    Loading,
    Seeking { end: f64 },
    Playing { end: f64 },
    Paused { end: f64 },
    Complete,
    Failed(String),
}

pub struct Preview {
    pub title: String,
    pub side: Side,
    pub player: Player,
    position: u8,
    phase: Phase,
    deadline: Instant,
}

impl Preview {
    pub fn new(title: String, side: Side, url: String, position: u8, waker: Waker) -> Self {
        let player = Player::new(url.as_str().into());
        player.set_waker(waker);
        Self {
            title,
            side,
            player,
            position,
            phase: Phase::Loading,
            deadline: Instant::now() + Duration::from_secs(25),
        }
    }

    pub fn status(&self) -> String {
        match &self.phase {
            Phase::Loading => "Opening media…".into(),
            Phase::Seeking { .. } => format!("Seeking to {}%…", self.position),
            Phase::Playing { end } => {
                format!("{:.1}s remaining", (end - self.player.time()).max(0.0))
            }
            Phase::Paused { .. } => "Paused".into(),
            Phase::Complete => "Sample ended".into(),
            Phase::Failed(error) => format!("Preview unavailable: {error}"),
        }
    }

    pub fn playback_action(&self) -> Option<&'static str> {
        match self.phase {
            Phase::Playing { .. } => Some("Pause"),
            Phase::Paused { .. } => Some("Resume"),
            _ => None,
        }
    }

    pub fn toggle_pause(&mut self) {
        match self.phase {
            Phase::Playing { end } => {
                self.player.pause();
                self.phase = Phase::Paused { end };
            }
            Phase::Paused { end } => {
                self.player.play();
                self.phase = Phase::Playing { end };
            }
            _ => {}
        }
    }

    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        if matches!(
            self.phase,
            Phase::Paused { .. } | Phase::Complete | Phase::Failed(_)
        ) {
            return false;
        }
        if let PlayerState::Failed(error) = self.player.state() {
            self.phase = Phase::Failed(error);
            return true;
        }
        match self.phase {
            Phase::Loading
                if let Some(duration) =
                    self.player.duration().filter(|d| d.is_finite() && *d > 0.0) =>
            {
                let start = (duration * f64::from(self.position) / 100.0)
                    .min((duration - SAMPLE_SECONDS).max(0.0));
                let end = (start + SAMPLE_SECONDS).min(duration);
                if start > 0.0 {
                    self.player.seek(start);
                    self.phase = Phase::Seeking { end };
                } else {
                    self.player.play();
                    self.phase = Phase::Playing { end };
                }
            }
            Phase::Seeking { end } if !self.player.is_seeking() => {
                self.player.play();
                self.phase = Phase::Playing { end };
            }
            Phase::Playing { end }
                if self.player.time() >= end
                    || matches!(self.player.state(), PlayerState::Ended) =>
            {
                self.player.pause();
                self.phase = Phase::Complete;
            }
            Phase::Loading | Phase::Seeking { .. } if Instant::now() >= self.deadline => {
                self.player.pause();
                self.phase = Phase::Failed("Opening or seeking took too long".into());
            }
            _ => {}
        }
        tx.wake_after(Duration::from_millis(40));
        true
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.player.pause();
    }
}
