//! A game script's world steps: test fixtures the logic thread applies at
//! their frame, so a headless run can reach a late-game event (a
//! superweapon's fire, an aircraft's crash) without playing up to it.
//! They change the game, so a replay played with them desyncs; they are
//! meant for skirmishes started from the command line.
//!
//! - `FRAME place LABEL TEMPLATE X Y [HEIGHT] [enemy]`: a new object of
//!   the template for the human (or the computer), at the world point,
//!   `HEIGHT` above the ground when given.
//! - `FRAME fire LABEL POWER X Y`: the labelled object's special power at
//!   the point, as a script fires it (`doSpecialPowerAtLocation`).
//! - `FRAME move LABEL X Y`: the human's labelled unit ordered to move.
//! - `FRAME kill LABEL`: `Object::kill`.
//! - `FRAME bases`: each player's command center, on stderr.

use std::collections::HashMap;
use std::io;

use crate::fog::kind_bit;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_logic::body::{self, DamageInfo};
use iron_dunes_logic::command_list::{GameMessage, MSG_DO_MOVETO};
use iron_dunes_logic::object::{new_object, set_position, ObjectId, OBJECT_STATUS_DESTROYED};
use iron_dunes_logic::special_power::do_special_power_at_location;
use iron_dunes_tools::headless::LiveFrame;

/// `GameMessage::MSG_CREATE_SELECTED_GROUP`.
use super::MSG_CREATE_SELECTED_GROUP;

#[derive(Debug, Clone, PartialEq)]
pub enum WorldStep {
    Place {
        label: String,
        template: String,
        at: [f32; 2],
        height: Option<f32>,
        enemy: bool,
    },
    Fire {
        label: String,
        power: String,
        at: [f32; 2],
    },
    Move {
        label: String,
        at: [f32; 2],
    },
    Kill {
        label: String,
    },
    Bases,
}

/// The world step of a script line's words after its time, if it is one.
pub fn parse(words: &[&str], bad: &dyn Fn() -> String) -> Option<Result<WorldStep, String>> {
    let num = |i: usize| -> Result<f32, String> {
        words.get(i).and_then(|v| v.parse().ok()).ok_or_else(bad)
    };
    let word = |i: usize| -> Result<String, String> {
        words.get(i).map(|w| w.to_string()).ok_or_else(bad)
    };
    let step = || -> Result<WorldStep, String> {
        Ok(match words[1] {
            "place" => {
                let mut rest = &words[6.min(words.len())..];
                let enemy = rest.last() == Some(&"enemy");
                if enemy {
                    rest = &rest[..rest.len() - 1];
                }
                let height = match rest {
                    [] => None,
                    [h] => Some(h.parse().map_err(|_| bad())?),
                    _ => return Err(bad()),
                };
                WorldStep::Place {
                    label: word(2)?,
                    template: word(3)?,
                    at: [num(4)?, num(5)?],
                    height,
                    enemy,
                }
            }
            "fire" => WorldStep::Fire {
                label: word(2)?,
                power: word(3)?,
                at: [num(4)?, num(5)?],
            },
            "move" if words.len() == 5 && words[2].parse::<f32>().is_err() => WorldStep::Move {
                label: word(2)?,
                at: [num(3)?, num(4)?],
            },
            "kill" => WorldStep::Kill { label: word(2)? },
            "bases" => WorldStep::Bases,
            _ => unreachable!(),
        })
    };
    match words.get(1).copied() {
        Some("place" | "fire" | "kill" | "bases") => Some(step()),
        // `move X Y` is the cursor's; `move LABEL X Y` a unit's.
        Some("move") if words.len() == 5 && words[2].parse::<f32>().is_err() => Some(step()),
        _ => None,
    }
}

/// The objects the steps placed, by label.
#[derive(Default)]
pub struct World {
    placed: HashMap<String, ObjectId>,
}

impl World {
    /// The object index of a label's object, while it lives.
    fn find(&self, frame: &LiveFrame<'_, '_>, label: &str) -> Option<usize> {
        let id = *self.placed.get(label)?;
        frame.list.registered.iter().copied().find(|&i| {
            let o = &frame.list.objects[i];
            o.id == id && o.status & OBJECT_STATUS_DESTROYED == 0
        })
    }

    pub fn run(&mut self, frame: &mut LiveFrame<'_, '_>, step: &WorldStep) -> io::Result<()> {
        let missing = |label: &str| {
            eprintln!("world step: no live object labelled {label}");
        };
        match step {
            WorldStep::Place {
                label,
                template,
                at,
                height,
                enemy,
            } => {
                let Some(t) = frame.ctx.things.find_index(template.as_bytes()) else {
                    eprintln!("world step: no template {template}");
                    return Ok(());
                };
                let player = if *enemy { frame.computer } else { frame.human };
                let team = frame.ctx.players.players[player].default_team;
                let index = new_object(frame.list, frame.ctx, t, team, 0)?;
                let ground = frame
                    .ctx
                    .terrain
                    .map_or(0.0, |g| g.ground_height(at[0], at[1]));
                let z = ground + height.unwrap_or(0.0);
                set_position(frame.list, frame.ctx, index, [at[0], at[1], z])?;
                let id = frame.list.objects[index].id;
                eprintln!(
                    "world step: {label} = {template} {id} at {at:?} z {z} (frame {})",
                    frame.ctx.frame
                );
                self.placed.insert(label.clone(), id);
            }
            WorldStep::Fire { label, power, at } => {
                let Some(index) = self.find(frame, label) else {
                    missing(label);
                    return Ok(());
                };
                let ground = frame
                    .ctx
                    .terrain
                    .map_or(0.0, |g| g.ground_height(at[0], at[1]));
                do_special_power_at_location(
                    frame.list,
                    frame.ctx,
                    index,
                    power.as_bytes(),
                    [at[0], at[1], ground],
                )?;
                eprintln!(
                    "world step: {label} fires {power} at {at:?} (frame {})",
                    frame.ctx.frame
                );
            }
            WorldStep::Move { label, at } => {
                let Some(index) = self.find(frame, label) else {
                    missing(label);
                    return Ok(());
                };
                let id = frame.list.objects[index].id;
                let ground = frame
                    .ctx
                    .terrain
                    .map_or(0.0, |g| g.ground_height(at[0], at[1]));
                let mut select = GameMessage::new(MSG_CREATE_SELECTED_GROUP, frame.human as i32);
                select.append_boolean_argument(true);
                select.append_object_id_argument(id);
                frame.commands.append(select);
                let mut go = GameMessage::new(MSG_DO_MOVETO, frame.human as i32);
                go.append_location_argument([at[0], at[1], ground]);
                frame.commands.append(go);
            }
            WorldStep::Kill { label } => {
                let Some(index) = self.find(frame, label) else {
                    missing(label);
                    return Ok(());
                };
                // `Object::kill`: unresistable, normal death, the whole health.
                let info = DamageInfo {
                    damage_type: DAMAGE_TYPE_NAMES
                        .iter()
                        .position(|n| *n == "UNRESISTABLE")
                        .expect("a damage type"),
                    death_type: DEATH_NAMES
                        .iter()
                        .position(|n| *n == "NORMAL")
                        .expect("a death type"),
                    source: None,
                    amount: body::max_health(&frame.list.objects[index]),
                    kill: true,
                    status_type: 0,
                };
                let pos = frame.list.objects[index].position;
                body::attempt_damage(frame.list, frame.ctx, index, &info)?;
                eprintln!(
                    "world step: {label} killed at {pos:?} (frame {})",
                    frame.ctx.frame
                );
            }
            WorldStep::Bases => {
                eprintln!(
                    "world step: the human is player {}, the computer {}",
                    frame.human, frame.computer
                );
                let cc = kind_bit("COMMANDCENTER");
                for &i in &frame.list.registered {
                    let o = &frame.list.objects[i];
                    if frame.ctx.things.templates[o.template].kind_of & cc != 0 {
                        eprintln!(
                            "world step: player {} command center {} at {:?}",
                            super::owner(frame.ctx, o),
                            o.id,
                            o.position
                        );
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{parse, WorldStep};

    fn step(line: &str) -> Option<Result<WorldStep, String>> {
        let words: Vec<&str> = line.split_whitespace().collect();
        parse(&words, &|| format!("bad: {line}"))
    }

    #[test]
    fn world_steps_parse_and_cursor_moves_stay_the_windows() {
        assert_eq!(
            step("30 place silo ChinaNuclearMissileLauncher 100 200.5"),
            Some(Ok(WorldStep::Place {
                label: "silo".into(),
                template: "ChinaNuclearMissileLauncher".into(),
                at: [100.0, 200.5],
                height: None,
                enemy: false,
            }))
        );
        assert_eq!(
            step("30 place jet AmericaJetRaptor 1 2 120 enemy"),
            Some(Ok(WorldStep::Place {
                label: "jet".into(),
                template: "AmericaJetRaptor".into(),
                at: [1.0, 2.0],
                height: Some(120.0),
                enemy: true,
            }))
        );
        assert_eq!(
            step("60 fire silo SuperweaponNeutronMissile 3 4"),
            Some(Ok(WorldStep::Fire {
                label: "silo".into(),
                power: "SuperweaponNeutronMissile".into(),
                at: [3.0, 4.0],
            }))
        );
        assert_eq!(
            step("61 move heli 5 6"),
            Some(Ok(WorldStep::Move {
                label: "heli".into(),
                at: [5.0, 6.0],
            }))
        );
        assert_eq!(
            step("62 kill heli"),
            Some(Ok(WorldStep::Kill {
                label: "heli".into()
            }))
        );
        assert_eq!(step("1 bases"), Some(Ok(WorldStep::Bases)));
        assert_eq!(step("5 move 10 20"), None);
        assert_eq!(step("5 shot a"), None);
        assert!(matches!(step("5 place x"), Some(Err(_))));
        assert!(matches!(step("5 place a T 1 2 3 4"), Some(Err(_))));
    }
}
