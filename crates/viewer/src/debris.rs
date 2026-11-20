// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `W3DDebrisDraw`'s animation states and its `FXFinal`.
//!
//! A `CreateDebris` nugget gives its debris an initial, a flying and a
//! final animation (`setAnimNames`). Each draw (`doDrawModule`) moves to
//! the final state once the debris is on the ground and has been drawn more
//! than three times, or to the next state as the current animation
//! completes (`isAnimationComplete`: a ONCE animation on its last frame; a
//! render object that is no HLod always counts as complete). Entering the
//! final state with a final animation sets it and plays `FXFinal`
//! (`FXList::doFXPos` at the drawable): the thrown technical gunner's
//! `FX_TechnicalGunnerHitsGround`, its `TechnicalBodyfall`.
//!
//! A final animation named `STOP` is the flying one, held still
//! (`m_finalStop`, `ANIM_MODE_MANUAL`).

use crate::animate::{Play, ANIM_MODE_LOOP, ANIM_MODE_MANUAL, ANIM_MODE_ONCE};
use crate::models::ModelLibrary;
use oxide_hour_core::name_key::NameKey;
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::object::{NewObjectContext, ObjectId, ObjectList, OBJECT_STATUS_DESTROYED};
use std::collections::HashMap;

const INITIAL: usize = 0;
const FLYING: usize = 1;
const FINAL: usize = 2;
/// `doDrawModule`'s `MIN_FINAL_FRAMES`.
const MIN_FINAL_FRAMES: u32 = 3;
/// `TheAnimModes`, by state.
const MODES: [usize; 3] = [ANIM_MODE_ONCE, ANIM_MODE_LOOP, ANIM_MODE_ONCE];
/// `WW3D::Get_Sync_Time` advances a logic frame's milliseconds a draw.
const DRAW_MS: f32 = 1000.0 / 30.0;

/// One debris drawable's module.
#[derive(Debug, Clone)]
struct DebrisDraw {
    /// `m_anims`: an animation id for each state, `None` for an empty name
    /// or one that did not load.
    anims: [Option<u32>; 3],
    final_stop: bool,
    fx_final: Option<NameKey>,
    /// The render object is an HLod (`isAnimationComplete` asks it).
    hlod: bool,
    /// `m_state`, `m_frames`.
    state: usize,
    frames: u32,
    /// The render object's animation (`Peek_Animation`) and whether it was
    /// set on this draw, so that this draw's render does not advance it.
    play: Option<Play>,
}

/// The debris drawables' draw modules, by object.
#[derive(Debug, Default)]
pub(crate) struct DebrisDraws {
    draws: HashMap<ObjectId, Option<DebrisDraw>>,
}

impl DebrisDraws {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// One drawn frame: each debris drawable in `view` (`[x0, y0, x1, y1]`,
    /// every one when `None`) runs `doDrawModule`; `fx` takes the
    /// `FXFinal` lists played.
    pub(crate) fn draw(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        view: Option<[f32; 4]>,
        fx: &mut Vec<(NameKey, [f32; 3])>,
    ) {
        let mut alive = Vec::new();
        for &index in &list.registered {
            let o = &list.objects[index];
            let Some(art) = o.debris.as_deref() else {
                continue;
            };
            if o.status & OBJECT_STATUS_DESTROYED != 0 {
                continue;
            }
            alive.push(o.id);
            let entry = self
                .draws
                .entry(o.id)
                .or_insert_with(|| new_draw(art, fs, library));
            let Some(d) = entry else {
                continue;
            };
            let in_view = view.is_none_or(|r| {
                (r[0]..=r[2]).contains(&o.position[0]) && (r[1]..=r[3]).contains(&o.position[1])
            });
            if !in_view || o.contained_by.is_some() {
                continue;
            }
            let above = oxide_hour_logic::ai::chase::is_above_terrain(list, ctx, index);
            if let Some(f) = d.draw_module(above, library) {
                fx.push((f, o.position));
            }
        }
        self.draws.retain(|id, _| alive.contains(id));
    }
}

/// `setModelName` and `setAnimNames`: `None` when the model makes no
/// render object, so `doDrawModule` does nothing.
fn new_draw(
    art: &oxide_hour_logic::object::DebrisArt,
    fs: &mut FileSystem,
    library: &mut ModelLibrary,
) -> Option<DebrisDraw> {
    let hlod = library.render_object_is_hlod(fs, &art.model)?;
    let mut anims = [None; 3];
    let mut final_stop = false;
    if let Some([initial, flying, last]) = &art.anims {
        let mut load = |name: &[u8]| {
            if name.is_empty() {
                None
            } else {
                library.animation(fs, name)
            }
        };
        anims[INITIAL] = load(initial);
        anims[FLYING] = load(flying);
        let last = if last.eq_ignore_ascii_case(b"STOP") {
            final_stop = true;
            flying
        } else {
            last
        };
        anims[FINAL] = load(last);
    }
    Some(DebrisDraw {
        anims,
        final_stop,
        fx_final: art.fx_final,
        hlod,
        state: INITIAL,
        frames: 0,
        play: None,
    })
}

impl DebrisDraw {
    /// `isAnimationComplete`.
    fn animation_complete(&self) -> bool {
        if !self.hlod {
            return true;
        }
        self.play.is_some_and(|p| p.complete())
    }

    /// `W3DDebrisDraw::doDrawModule`, then the render's
    /// `Single_Anim_Progress`; the `FXFinal` played, if any.
    fn draw_module(&mut self, above_terrain: bool, library: &ModelLibrary) -> Option<NameKey> {
        let old_state = self.state;
        if self.state != FINAL && !above_terrain && self.frames > MIN_FINAL_FRAMES {
            self.state = FINAL;
        } else if self.state < FINAL && self.animation_complete() {
            self.state += 1;
        }
        let mut played = None;
        let mut set = false;
        if let Some(anim) = self.anims[self.state] {
            if self.play.map(|p| p.anim) != Some(anim) || old_state != self.state {
                let mut mode = MODES[self.state];
                if self.state == FINAL {
                    played = self.fx_final;
                    if self.final_stop {
                        mode = ANIM_MODE_MANUAL;
                    }
                }
                let a = library.anim(anim);
                self.play = Some(Play {
                    anim,
                    frame: 0.0,
                    frames: a.num_frames.max(1),
                    frame_rate: a.frame_rate,
                    mode,
                    direction: 1.0,
                    multiplier: 1.0,
                });
                set = true;
            }
        }
        self.frames += 1;
        // The render: `Set_Animation` took this sync time, so the draw that
        // set it does not move it.
        if !set {
            if let Some(p) = &mut self.play {
                p.advance(DRAW_MS);
            }
        }
        played
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(anims: [Option<u32>; 3], hlod: bool) -> DebrisDraw {
        DebrisDraw {
            anims,
            final_stop: false,
            fx_final: Some(7),
            hlod,
            state: INITIAL,
            frames: 0,
            play: None,
        }
    }

    fn library() -> ModelLibrary {
        let mut l = ModelLibrary::new();
        // Three animations of 10 frames at 30 per second.
        for _ in 0..3 {
            l.add_test_animation(10, 30.0);
        }
        l
    }

    #[test]
    fn a_thrown_body_plays_its_final_fx_once_on_its_fifth_draw_on_the_ground() {
        let lib = library();
        let mut d = draw([Some(0), Some(1), Some(2)], true);
        let played: Vec<_> = (0..12).map(|_| d.draw_module(false, &lib)).collect();
        // m_frames is 0..3 on the first four draws, so the fifth lands.
        assert_eq!(played.iter().position(|p| p.is_some()), Some(4));
        assert_eq!(played.iter().filter(|p| p.is_some()).count(), 1);
    }

    #[test]
    fn in_the_air_the_flying_loop_never_completes_so_no_fx() {
        let lib = library();
        let mut d = draw([Some(0), Some(1), Some(2)], true);
        for _ in 0..200 {
            assert_eq!(d.draw_module(true, &lib), None);
        }
        assert_eq!(d.state, FLYING);
        assert_eq!(d.draw_module(false, &lib), Some(7));
    }

    #[test]
    fn without_a_flying_animation_the_completed_initial_one_moves_on_to_final_in_the_air() {
        let lib = library();
        let mut d = draw([Some(0), None, Some(2)], true);
        let first = (0..40).position(|_| d.draw_module(true, &lib).is_some());
        // Set on draw 0, advanced on draws 1-9 to frame 9 (complete), seen
        // complete on draw 10 (to FLYING, no anim) and again on 11.
        assert_eq!(first, Some(11));
    }

    #[test]
    fn without_a_final_animation_no_fx_plays() {
        let lib = library();
        let mut d = draw([Some(0), Some(1), None], true);
        for _ in 0..20 {
            assert_eq!(d.draw_module(false, &lib), None);
        }
        assert_eq!(d.state, FINAL);
    }

    #[test]
    fn a_render_object_that_is_no_hlod_counts_its_animation_complete() {
        let lib = library();
        let mut d = draw([Some(0), Some(1), Some(2)], false);
        let played: Vec<_> = (0..4).map(|_| d.draw_module(true, &lib)).collect();
        // Complete on the first draw (to FLYING) and the second (FINAL).
        assert_eq!(played, vec![None, Some(7), None, None]);
    }
}
