//! Unit responses: the hook `play` calls when the human selects units or
//! orders them, as `Drawable`'s `VoiceSelect`/`VoiceMove`/`VoiceAttack`
//! play in retail. The audio engine (`audio/*`) implements
//! [`VoicePlayer`] and is handed to the window as
//! `Option<Box<dyn VoicePlayer>>`; without one the calls do nothing.

use oxide_hour_logic::object::ObjectId;

/// Which of the template's voices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
    /// `VoiceSelect`: a unit of the human's became selected.
    Select,
    /// `VoiceMove`: a move (or attack-move, rally point) order.
    Move,
    /// `VoiceAttack`: an attack order on an object.
    Attack,
}

pub trait VoicePlayer: Send {
    /// Play `kind` for `object`, an instance of thing template `template`.
    fn play_voice(&mut self, object: ObjectId, template: usize, kind: Voice);
    /// Play a 2D interface sound (`GUIClick` and the like).
    fn play_ui(&mut self, event: &'static str);
}

/// A player without audio that logs the calls, for `--autotest`.
#[derive(Debug, Default)]
pub struct VoiceEcho {
    pub calls: usize,
}

impl VoicePlayer for VoiceEcho {
    fn play_voice(&mut self, object: ObjectId, template: usize, kind: Voice) {
        self.calls += 1;
        eprintln!("voice: {kind:?} for object {object} (template {template})");
    }

    fn play_ui(&mut self, event: &'static str) {
        eprintln!("ui sound: {event}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_echo_counts_the_calls() {
        let mut echo = VoiceEcho::default();
        let player: &mut dyn VoicePlayer = &mut echo;
        player.play_voice(5, 12, Voice::Move);
        player.play_voice(5, 12, Voice::Select);
        assert_eq!(echo.calls, 2);
    }
}
