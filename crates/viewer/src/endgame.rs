//! The end of a `play` game, as `VictoryConditions` decides it: once a
//! single alliance is left (`m_singleAllianceRemaining`), the human has won
//! unless it is among the defeated (`m_isDefeated`); a defeated human has
//! lost at once. The window only reads those fields.

use crate::hud::HudFrame;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Victory,
    Defeat,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Victory => "VICTORY",
            Outcome::Defeat => "DEFEAT",
        }
    }
}

/// The human's outcome, or `None` while the game goes on.
pub fn outcome(single_alliance_remaining: bool, human_defeated: bool) -> Option<Outcome> {
    if human_defeated {
        Some(Outcome::Defeat)
    } else if single_alliance_remaining {
        Some(Outcome::Victory)
    } else {
        None
    }
}

/// The overlay: the screen dimmed, the outcome in large letters and how to
/// leave.
pub fn draw(frame: &mut HudFrame, outcome: Outcome, width: f32, height: f32, seconds: u32) {
    frame.rect(0.0, 0.0, width, height, [0.0, 0.0, 0.0, 0.45]);
    let colour = match outcome {
        Outcome::Victory => [1.0, 0.85, 0.25, 1.0],
        Outcome::Defeat => [0.95, 0.25, 0.2, 1.0],
    };
    let label = outcome.label();
    let scale = (width / 160.0).clamp(4.0, 12.0);
    let w = HudFrame::text_width(label, scale);
    let y = height * 0.38;
    frame.rect(
        0.0,
        y - scale * 4.0,
        width,
        scale * 15.0,
        [0.0, 0.0, 0.0, 0.55],
    );
    frame.text(
        (width - w) / 2.0 + scale * 0.4,
        y + scale * 0.4,
        scale,
        label,
        [0.0, 0.0, 0.0, 0.8],
    );
    frame.text((width - w) / 2.0, y, scale, label, colour);
    let note = format!(
        "GAME OVER AT {}:{:02}  -  PRESS ESC TO LEAVE",
        seconds / 60,
        seconds % 60
    );
    let small = 2.0;
    let nw = HudFrame::text_width(&note, small);
    frame.text(
        (width - nw) / 2.0,
        y + scale * 9.0,
        small,
        &note,
        [0.9, 0.9, 0.9, 1.0],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outcome_follows_the_victory_conditions() {
        assert_eq!(outcome(false, false), None);
        assert_eq!(outcome(true, false), Some(Outcome::Victory));
        assert_eq!(outcome(true, true), Some(Outcome::Defeat));
        // Eliminated while others still fight: lost already.
        assert_eq!(outcome(false, true), Some(Outcome::Defeat));
    }

    #[test]
    fn the_overlay_draws() {
        let mut frame = HudFrame::new(1280.0, 800.0, false);
        draw(&mut frame, Outcome::Victory, 1280.0, 800.0, 75);
        assert!(!frame.is_empty());
    }
}
