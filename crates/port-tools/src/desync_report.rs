// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Not in retail: the report each peer of a LAN game writes when the CRC
//! exchange finds a desync, and the diff of two peers' reports.
//!
//! A report holds the validation that failed (the frame it ran on, every
//! player's CRC, our own) and the per-object CRC dump of the logic on the
//! CRC frame our compared CRC was computed on, in the replay runner's
//! `--crc-dump` format ([`crate::replay::crc_debug_frame_text`], the
//! community build's `DebugFrame_%06d.txt`). The mismatch is only seen when
//! the CRC messages execute, some frames after that CRC frame, so the LAN
//! loop builds the dump on every CRC frame and keeps the last few; the
//! report says which frame its dump is for (`dump_frame`).
//!
//! The file is text:
//!
//! ```text
//! iron-dunes desync report 1
//! frame 245
//! crc_frame 200
//! local_player 3
//! num_players 2
//! local_crc 1A2B3C4D
//! crc 2 slot 0 1A2B3C4D
//! crc 3 slot 1 0BADF00D
//! dump_frame 200
//! dump
//! 200:00000 CRC at start of frame 200 is 0x00000000
//! ...
//! ```
//!
//! [`diff`] compares two dumps object by object (by object ID): the first
//! object whose lines differ, with its template and the first differing
//! field, and how many objects and other lines differ in all.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io;

// A file-format name, kept from Iron Dunes for 1.0.0 compatibility: desync-diff reads 1.0.0 reports.
const MAGIC: &str = "iron-dunes desync report 1";

/// One player's CRC in the failed validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportCrc {
    /// `ThePlayerList` index.
    pub player: i32,
    /// The game slot of that player, if any.
    pub slot: Option<usize>,
    pub crc: u32,
}

/// One peer's desync report.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DesyncReport {
    /// The logic frame the mismatching CRCs executed and were compared on.
    pub frame: u32,
    /// The CRC frame our compared CRC was computed on, if known.
    pub crc_frame: Option<u32>,
    /// Our player index.
    pub local_player: i32,
    /// The connected players the CRCs were counted against.
    pub num_players: usize,
    /// Our compared CRC.
    pub local_crc: Option<u32>,
    /// Every player's cached CRC.
    pub crcs: Vec<ReportCrc>,
    /// The frame the dump was taken on, if there is a dump.
    pub dump_frame: Option<u32>,
    /// The dump's lines, without their `frame:index ` prefix.
    pub dump: Vec<String>,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

impl DesyncReport {
    /// The report's text (see the module docs).
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let opt = |v: Option<u32>| v.map_or_else(|| "none".to_owned(), |v| v.to_string());
        let _ = writeln!(out, "{MAGIC}");
        let _ = writeln!(out, "frame {}", self.frame);
        let _ = writeln!(out, "crc_frame {}", opt(self.crc_frame));
        let _ = writeln!(out, "local_player {}", self.local_player);
        let _ = writeln!(out, "num_players {}", self.num_players);
        let _ = writeln!(
            out,
            "local_crc {}",
            self.local_crc
                .map_or_else(|| "none".to_owned(), |c| format!("{c:08X}"))
        );
        for crc in &self.crcs {
            let slot = crc.slot.map_or_else(|| "-".to_owned(), |s| s.to_string());
            let _ = writeln!(out, "crc {} slot {slot} {:08X}", crc.player, crc.crc);
        }
        let _ = writeln!(out, "dump_frame {}", opt(self.dump_frame));
        let _ = writeln!(out, "dump");
        let frame = self.dump_frame.unwrap_or(0);
        for (index, line) in self.dump.iter().enumerate() {
            let _ = writeln!(out, "{frame}:{index:05} {line}");
        }
        out
    }

    /// Parses [`Self::to_text`]'s format.
    pub fn parse(text: &str) -> io::Result<Self> {
        let mut lines = text.lines();
        if lines.next().map(str::trim_end) != Some(MAGIC) {
            return Err(invalid("not a desync report"));
        }
        let mut report = DesyncReport::default();
        let num = |value: &str| -> io::Result<u32> {
            value
                .parse()
                .map_err(|_| invalid(format!("bad number {value:?}")))
        };
        let opt = |value: &str| -> io::Result<Option<u32>> {
            if value == "none" {
                Ok(None)
            } else {
                num(value).map(Some)
            }
        };
        let hex = |value: &str| -> io::Result<u32> {
            u32::from_str_radix(value, 16).map_err(|_| invalid(format!("bad CRC {value:?}")))
        };
        for line in lines.by_ref() {
            let line = line.trim_end();
            if line == "dump" {
                break;
            }
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            match key {
                "frame" => report.frame = num(value)?,
                "crc_frame" => report.crc_frame = opt(value)?,
                "local_player" => {
                    report.local_player = value
                        .parse()
                        .map_err(|_| invalid(format!("bad player {value:?}")))?
                }
                "num_players" => report.num_players = num(value)? as usize,
                "local_crc" => {
                    report.local_crc = if value == "none" {
                        None
                    } else {
                        Some(hex(value)?)
                    }
                }
                "crc" => {
                    let parts: Vec<&str> = value.split(' ').collect();
                    let [player, "slot", slot, crc] = parts[..] else {
                        return Err(invalid(format!("bad crc line {line:?}")));
                    };
                    report.crcs.push(ReportCrc {
                        player: player
                            .parse()
                            .map_err(|_| invalid(format!("bad player {player:?}")))?,
                        slot: if slot == "-" {
                            None
                        } else {
                            Some(num(slot)? as usize)
                        },
                        crc: hex(crc)?,
                    });
                }
                "dump_frame" => report.dump_frame = opt(value)?,
                "" => {}
                _ => return Err(invalid(format!("unknown report line {line:?}"))),
            }
        }
        for line in lines {
            // `frame:index text`; the text may be empty.
            let line = line.trim_end_matches(['\r', '\n']);
            let text = match line.split_once(' ') {
                Some((prefix, text)) if prefix.contains(':') => text,
                _ if line.contains(':') && !line.contains(' ') => "",
                _ => return Err(invalid(format!("bad dump line {line:?}"))),
            };
            report.dump.push(text.to_owned());
        }
        Ok(report)
    }
}

/// One object's lines in a dump.
#[derive(Debug, Default)]
struct ObjectLines {
    template: String,
    lines: Vec<String>,
}

/// A dump split into objects (by ID, with their weapon and transform
/// lines) and the remaining lines in order.
#[derive(Debug, Default)]
struct SplitDump {
    objects: BTreeMap<u32, ObjectLines>,
    /// Object IDs in dump order.
    order: Vec<u32>,
    other: Vec<String>,
}

/// `CRC of Object <id> (<template>), ...`: the ID and template.
fn object_header(line: &str) -> Option<(u32, String)> {
    let rest = line.strip_prefix("CRC of Object ")?;
    let (id, rest) = rest.split_once(' ')?;
    let id = id.parse().ok()?;
    let template = rest
        .strip_prefix('(')
        .and_then(|r| r.split_once(')'))
        .map_or_else(String::new, |(t, _)| t.to_owned());
    Some((id, template))
}

/// `transform of <id>: ...`: the ID.
fn transform_id(line: &str) -> Option<u32> {
    let rest = line.strip_prefix("transform of ")?;
    rest.split_once(':')?.0.parse().ok()
}

fn split_dump(lines: &[String]) -> SplitDump {
    let mut split = SplitDump::default();
    let mut current: Option<u32> = None;
    let add = |split: &mut SplitDump, id: u32, template: Option<String>, line: &str| {
        let entry = split.objects.entry(id).or_insert_with(|| {
            split.order.push(id);
            ObjectLines::default()
        });
        if let Some(template) = template {
            entry.template = template;
        }
        entry.lines.push(line.to_owned());
    };
    for line in lines {
        if let Some((id, template)) = object_header(line) {
            add(&mut split, id, Some(template), line);
            current = Some(id);
        } else if let Some(id) = transform_id(line) {
            // Logged just before its object's line.
            add(&mut split, id, None, line);
            current = Some(id);
        } else if let Some(id) = current.filter(|_| line.starts_with("CRC of weapon ")) {
            add(&mut split, id, None, line);
        } else {
            current = None;
            split.other.push(line.clone());
        }
    }
    split
}

/// A line's fields as `(name, value)`: `name: value, ` segments, or for a
/// weapon line its `name value` pairs after the weapon's name.
fn fields(line: &str) -> Vec<(String, String)> {
    if let Some(rest) = line.strip_prefix("CRC of weapon ") {
        let (weapon, rest) = rest.split_once(": ").unwrap_or((rest, ""));
        let mut out = vec![("weapon".to_owned(), weapon.to_owned())];
        let tokens: Vec<&str> = rest.split_whitespace().collect();
        for pair in tokens.chunks(2) {
            out.push((
                pair[0].to_owned(),
                pair.get(1).copied().unwrap_or("").to_owned(),
            ));
        }
        return out;
    }
    line.trim_end_matches([',', ' '])
        .split(", ")
        .map(|segment| match segment.split_once(": ") {
            Some((name, value)) => (name.to_owned(), value.to_owned()),
            None => (segment.to_owned(), String::new()),
        })
        .collect()
}

/// The first field two lines disagree on: (name, A's value, B's value).
fn first_field(a: &str, b: &str) -> (String, String, String) {
    let (fa, fb) = (fields(a), fields(b));
    for index in 0..fa.len().max(fb.len()) {
        match (fa.get(index), fb.get(index)) {
            (Some(x), Some(y)) if x == y => {}
            (Some(x), Some(y)) if x.0 == y.0 => return (x.0.clone(), x.1.clone(), y.1.clone()),
            (x, y) => {
                let name = x.or(y).map_or_else(String::new, |f| f.0.clone());
                let value = |f: Option<&(String, String)>| {
                    f.map_or_else(|| "<missing>".to_owned(), |f| format!("{}: {}", f.0, f.1))
                };
                return (name, value(x), value(y));
            }
        }
    }
    (String::new(), a.to_owned(), b.to_owned())
}

/// Where two dumps first disagree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Difference {
    /// An object in both dumps whose lines differ.
    Object {
        id: u32,
        template: String,
        field: String,
        a: String,
        b: String,
    },
    /// An object in only one dump (`in_a`: which).
    ObjectMissing {
        id: u32,
        template: String,
        in_a: bool,
    },
    /// A line outside the objects (seed, partition, players, AI): the
    /// index among those lines.
    Line {
        index: usize,
        field: String,
        a: String,
        b: String,
    },
}

/// The result of [`diff`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DesyncDiff {
    /// The first object (in A's dump order) that differs or is missing,
    /// else the first other line that differs.
    pub first: Option<Difference>,
    /// Objects in both dumps whose lines differ.
    pub objects_differing: usize,
    pub objects_only_in_a: usize,
    pub objects_only_in_b: usize,
    /// Lines outside the objects that differ (or are in one dump only).
    pub lines_differing: usize,
    pub objects_compared: usize,
}

/// Compares two reports' dumps (see the module docs).
pub fn diff(a: &DesyncReport, b: &DesyncReport) -> DesyncDiff {
    let (sa, sb) = (split_dump(&a.dump), split_dump(&b.dump));
    let mut out = DesyncDiff::default();
    let mut first_object = None;
    let consider = |out: &mut Option<Difference>, d: Difference| {
        if out.is_none() {
            *out = Some(d);
        }
    };
    // A's order, then B's objects A lacks.
    let order = sa
        .order
        .iter()
        .chain(sb.order.iter().filter(|id| !sa.objects.contains_key(id)));
    for &id in order {
        match (sa.objects.get(&id), sb.objects.get(&id)) {
            (Some(x), Some(y)) => {
                out.objects_compared += 1;
                if x.lines == y.lines {
                    continue;
                }
                out.objects_differing += 1;
                let at = (0..x.lines.len().max(y.lines.len()))
                    .find(|&i| x.lines.get(i) != y.lines.get(i))
                    .expect("the lines differ");
                let (field, va, vb) = match (x.lines.get(at), y.lines.get(at)) {
                    (Some(la), Some(lb)) => first_field(la, lb),
                    (la, lb) => (
                        "line".to_owned(),
                        la.cloned().unwrap_or_else(|| "<missing>".to_owned()),
                        lb.cloned().unwrap_or_else(|| "<missing>".to_owned()),
                    ),
                };
                consider(
                    &mut first_object,
                    Difference::Object {
                        id,
                        template: x.template.clone(),
                        field,
                        a: va,
                        b: vb,
                    },
                );
            }
            (Some(x), None) | (None, Some(x)) => {
                let in_a = sa.objects.contains_key(&id);
                if in_a {
                    out.objects_only_in_a += 1;
                } else {
                    out.objects_only_in_b += 1;
                }
                consider(
                    &mut first_object,
                    Difference::ObjectMissing {
                        id,
                        template: x.template.clone(),
                        in_a,
                    },
                );
            }
            (None, None) => {}
        }
    }
    let mut first_line = None;
    for index in 0..sa.other.len().max(sb.other.len()) {
        let (x, y) = (sa.other.get(index), sb.other.get(index));
        if x == y {
            continue;
        }
        out.lines_differing += 1;
        let (field, va, vb) = match (x, y) {
            (Some(x), Some(y)) => first_field(x, y),
            _ => (
                "line".to_owned(),
                x.cloned().unwrap_or_else(|| "<missing>".to_owned()),
                y.cloned().unwrap_or_else(|| "<missing>".to_owned()),
            ),
        };
        consider(
            &mut first_line,
            Difference::Line {
                index,
                field,
                a: va,
                b: vb,
            },
        );
    }
    out.first = first_object.or(first_line);
    out
}

/// [`diff`] as `desync-diff` prints it.
pub fn diff_text(a: &DesyncReport, b: &DesyncReport) -> String {
    let d = diff(a, b);
    let mut out = String::new();
    let frame = |r: &DesyncReport| {
        r.dump_frame
            .map_or_else(|| "none".to_owned(), |f| f.to_string())
    };
    let _ = writeln!(
        out,
        "report A: desync frame {} dump frame {}; report B: desync frame {} dump frame {}",
        a.frame,
        frame(a),
        b.frame,
        frame(b)
    );
    if a.dump_frame != b.dump_frame {
        let _ = writeln!(out, "warning: the dumps are of different frames");
    }
    match &d.first {
        Some(Difference::Object {
            id,
            template,
            field,
            a,
            b,
        }) => {
            let _ = writeln!(
                out,
                "first difference: object {id} ({template}) field {field}: A {a} | B {b}"
            );
        }
        Some(Difference::ObjectMissing { id, template, in_a }) => {
            let _ = writeln!(
                out,
                "first difference: object {id} ({template}) only in {}",
                if *in_a { "A" } else { "B" }
            );
        }
        Some(Difference::Line { index, field, a, b }) => {
            let _ = writeln!(
                out,
                "first difference: non-object line {index} field {field}: A {a} | B {b}"
            );
        }
        None => {
            let _ = writeln!(out, "the dumps are identical");
        }
    }
    let _ = writeln!(
        out,
        "summary: {} objects compared, {} differ, {} only in A, {} only in B, {} other lines differ",
        d.objects_compared,
        d.objects_differing,
        d.objects_only_in_a,
        d.objects_only_in_b,
        d.lines_differing
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(dump: &[&str]) -> DesyncReport {
        DesyncReport {
            frame: 245,
            crc_frame: Some(200),
            local_player: 3,
            num_players: 2,
            local_crc: Some(0x1A2B_3C4D),
            crcs: vec![
                ReportCrc {
                    player: 2,
                    slot: Some(0),
                    crc: 0x1A2B_3C4D,
                },
                ReportCrc {
                    player: 3,
                    slot: None,
                    crc: 0x0BAD_F00D,
                },
            ],
            dump_frame: Some(200),
            dump: dump.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    const A: &[&str] = &[
        "CRC at start of frame 200 is 0x00000000",
        "CRC of Object 7 (AmericaTankCrusader), owned by player 2, team: 5, m_privateStatus: 0, getTransformMatrix(): 11111111, m_id: 7, health: 480/43F00000, ",
        "CRC of weapon CrusaderTankGun: m_wslot 0 m_ammoInClip 1 m_lastFireFrame 150 ",
        "CRC of Object 5 (AmericaCommandCenter), owned by player 2, team: 5, m_privateStatus: 0, m_id: 5, health: 5000/459C4000, ",
        "RandomSeed: 12345",
        "CRC for frame 200 is 0x1A2B3C4D",
    ];

    #[test]
    fn a_report_round_trips_through_its_text() {
        let r = report(A);
        let text = r.to_text();
        assert!(text.starts_with("iron-dunes desync report 1\nframe 245\n"));
        assert!(text.contains("\ncrc 3 slot - 0BADF00D\n"));
        assert!(text.contains("\n200:00004 RandomSeed: 12345\n"));
        assert_eq!(DesyncReport::parse(&text).expect("parse"), r);
    }

    #[test]
    fn identical_dumps_have_no_difference() {
        let d = diff(&report(A), &report(A));
        assert_eq!(d.first, None);
        assert_eq!(d.objects_compared, 2);
        assert_eq!(d.objects_differing + d.lines_differing, 0);
    }

    #[test]
    fn the_diff_names_the_first_differing_object_and_field() {
        let mut b: Vec<&str> = A.to_vec();
        b[2] = "CRC of weapon CrusaderTankGun: m_wslot 0 m_ammoInClip 0 m_lastFireFrame 150 ";
        b[3] = "CRC of Object 5 (AmericaCommandCenter), owned by player 2, team: 5, m_privateStatus: 0, m_id: 5, health: 4990/459BE000, ";
        b[4] = "RandomSeed: 54321";
        let d = diff(&report(A), &report(&b));
        assert_eq!(
            d.first,
            Some(Difference::Object {
                id: 7,
                template: "AmericaTankCrusader".to_owned(),
                field: "m_ammoInClip".to_owned(),
                a: "1".to_owned(),
                b: "0".to_owned(),
            })
        );
        assert_eq!(d.objects_differing, 2);
        assert_eq!(d.lines_differing, 1);
        let text = diff_text(&report(A), &report(&b));
        assert!(
            text.contains("object 7 (AmericaTankCrusader) field m_ammoInClip: A 1 | B 0"),
            "{text}"
        );
        assert!(text.contains("2 objects compared, 2 differ"), "{text}");
    }

    #[test]
    fn object_fields_and_missing_objects_are_reported() {
        let mut b: Vec<&str> = A.to_vec();
        b[1] = "CRC of Object 7 (AmericaTankCrusader), owned by player 2, team: 5, m_privateStatus: 0, getTransformMatrix(): 22222222, m_id: 7, health: 480/43F00000, ";
        let d = diff(&report(A), &report(&b));
        assert!(matches!(
            &d.first,
            Some(Difference::Object { id: 7, field, a, b, .. })
                if field == "getTransformMatrix()" && a == "11111111" && b == "22222222"
        ));

        let b: Vec<&str> = A
            .iter()
            .copied()
            .filter(|l| !l.contains("Object 5"))
            .collect();
        let d = diff(&report(A), &report(&b));
        assert_eq!(
            d.first,
            Some(Difference::ObjectMissing {
                id: 5,
                template: "AmericaCommandCenter".to_owned(),
                in_a: true,
            })
        );
        assert_eq!(d.objects_only_in_a, 1);
    }

    #[test]
    fn only_non_object_lines_differ() {
        let mut b: Vec<&str> = A.to_vec();
        b[4] = "RandomSeed: 54321";
        let d = diff(&report(A), &report(&b));
        assert_eq!(
            d.first,
            Some(Difference::Line {
                index: 1,
                field: "RandomSeed".to_owned(),
                a: "12345".to_owned(),
                b: "54321".to_owned(),
            })
        );
    }
}
