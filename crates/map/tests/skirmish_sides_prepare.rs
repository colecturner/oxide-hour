//! `SidesList::prepareForMP_or_Skirmish`: the map's sides and teams are
//! saved, then the non-civilian sides are removed from the live list.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_map::logical::LogicalMap;
use oxide_hour_map::script::ScriptTemplateKeys;
use oxide_hour_map::sides::{SidesInfo, SkirmishSides};
use std::io;

const LABELS: &[&str] = &[
    "SidesList",
    "PlayerScriptsList",
    "ScriptList",
    "Script",
    "ScriptGroup",
    "playerName",
    "playerFaction",
    "teamName",
    "teamOwner",
];

/// The table-of-contents id of a label.
fn id(label: &str) -> i32 {
    LABELS.iter().position(|l| *l == label).unwrap() as i32 + 1
}

#[derive(Default, Clone)]
struct Body(Vec<u8>);

impl Body {
    fn int(mut self, value: i32) -> Self {
        self.0.extend(value.to_le_bytes());
        self
    }
    fn real(mut self, value: f32) -> Self {
        self.0.extend(value.to_le_bytes());
        self
    }
    fn byte(mut self, value: u8) -> Self {
        self.0.push(value);
        self
    }
    fn string(mut self, value: &str) -> Self {
        self.0.extend((value.len() as u16).to_le_bytes());
        self.0.extend(value.as_bytes());
        self
    }
    /// A dictionary of ASCII strings.
    fn dict(mut self, pairs: &[(&str, &str)]) -> Self {
        self.0.extend((pairs.len() as u16).to_le_bytes());
        for (key, value) in pairs {
            self = self.int((id(key) << 8) | 3).string(value);
        }
        self
    }
    fn bytes(mut self, data: &[u8]) -> Self {
        self.0.extend(data);
        self
    }
    fn chunk(self, label: &str, version: u16) -> Vec<u8> {
        let mut out = (id(label) as u32).to_le_bytes().to_vec();
        out.extend(version.to_le_bytes());
        out.extend((self.0.len() as i32).to_le_bytes());
        out.extend(self.0);
        out
    }
}

fn file(chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"CkMp".to_vec();
    out.extend((LABELS.len() as i32).to_le_bytes());
    for (i, label) in LABELS.iter().enumerate() {
        out.push(label.len() as u8);
        out.extend(label.as_bytes());
        out.extend((i as u32 + 1).to_le_bytes());
    }
    out.extend(chunks.concat());
    // An unparsed chunk last, so no chunk under test ends the file (a chunk
    // whose header ends the file is not parsed, and a file without chunks
    // fails to parse).
    out.extend(Body::default().int(0).chunk("Script", 1));
    out
}

fn new_map() -> LogicalMap {
    let mut name_keys = NameKeyGenerator::default();
    let templates = ScriptTemplateKeys::new(&mut name_keys);
    LogicalMap::new(name_keys, templates)
}

fn load(data: &[u8]) -> io::Result<LogicalMap> {
    let mut map = new_map();
    map.load(data)?;
    Ok(map)
}

/// A side with no build list.
fn side(name: &str, faction: &str) -> Body {
    Body::default()
        .dict(&[("playerName", name), ("playerFaction", faction)])
        .int(0)
}

/// A side with one build list entry, to check that the saved side is a deep
/// copy.
fn side_with_build(name: &str, faction: &str) -> Body {
    Body::default()
        .dict(&[("playerName", name), ("playerFaction", faction)])
        .int(1)
        .string("Barracks")
        .string("AmericaBarracks")
        .real(10.0)
        .real(20.0)
        .real(30.0)
        .real(1.5)
        .byte(1)
        .int(2)
}

fn team(name: &str, owner: &str) -> Body {
    Body::default().dict(&[("teamName", name), ("teamOwner", owner)])
}

fn sides(version: u16, sides: &[Body], teams: &[Body], scripts: &[Vec<u8>]) -> Vec<u8> {
    let mut body = Body::default().int(sides.len() as i32);
    for side in sides {
        body = body.bytes(&side.0);
    }
    if version >= 2 {
        body = body.int(teams.len() as i32);
        for team in teams {
            body = body.bytes(&team.0);
        }
    }
    body.bytes(&scripts.concat()).chunk("SidesList", version)
}

/// A script with no conditions or actions, which still counts as a script.
fn script(name: &str) -> Vec<u8> {
    Body::default()
        .string(name)
        .string("comment")
        .string("")
        .string("")
        .bytes(&[1, 0, 1, 0, 1, 0])
        .int(30)
        .chunk("Script", 2)
}

fn script_list(scripts: &[Vec<u8>], groups: &[Vec<u8>]) -> Vec<u8> {
    let mut body = Body::default();
    for script in scripts {
        body = body.bytes(script);
    }
    for group in groups {
        body = body.bytes(group);
    }
    body.chunk("ScriptList", 1)
}

fn empty_list() -> Vec<u8> {
    script_list(&[], &[])
}

fn player_scripts(lists: &[Vec<u8>]) -> Vec<u8> {
    Body::default()
        .bytes(&lists.concat())
        .chunk("PlayerScriptsList", 1)
}

fn key(map: &mut LogicalMap, name: &str) -> u32 {
    map.name_keys.name_to_key(name.as_bytes())
}

fn ascii(map: &mut LogicalMap, dict: &Dict, name: &str) -> Option<String> {
    match dict.get(key(map, name)) {
        Some(DictValue::AsciiString(value)) => Some(String::from_utf8_lossy(value).into_owned()),
        _ => None,
    }
}

fn names(map: &mut LogicalMap, sides: &[SidesInfo]) -> Vec<String> {
    sides
        .iter()
        .map(|side| ascii(map, &side.dict, "playerName").unwrap())
        .collect()
}

fn team_names(map: &mut LogicalMap, teams: &[Dict]) -> Vec<String> {
    teams
        .iter()
        .map(|team| ascii(map, team, "teamName").unwrap())
        .collect()
}

#[test]
fn saves_every_side_and_team_then_keeps_the_civilian_side() {
    let teams = [
        team("teamPlayer_1", "Player_1"),
        team("teamPlayer_2", "Player_2"),
    ];
    let data = file(&[sides(
        2,
        &[
            side("", ""),
            side_with_build("Player_1", "FactionAmerica"),
            side("Civilian", "FactionCivilian"),
            side("Player_2", "FactionGLA"),
        ],
        &teams,
        &[],
    )]);
    let mut map = load(&data).unwrap();
    let before_sides = map.sides.sides.clone();
    let before_teams = map.sides.teams.clone();
    assert_eq!(
        names(&mut map, &before_sides),
        ["", "Player_1", "Civilian", "Player_2"]
    );
    // validateSides adds the missing default teams; the two map teams keep
    // their order at the front.
    assert_eq!(
        team_names(&mut map, &before_teams)[..2],
        ["teamPlayer_1", "teamPlayer_2"]
    );
    assert_eq!(before_teams.len(), 4);
    let build = before_sides[1].build_list[0].clone();

    let saved: SkirmishSides = map.sides.prepare_for_mp_or_skirmish(&mut map.name_keys);

    assert_eq!(saved.sides, before_sides);
    assert_eq!(saved.sides.len(), 4);
    assert_eq!(saved.sides[1].build_list[0], build);
    assert_eq!(
        names(&mut map, &saved.sides),
        ["", "Player_1", "Civilian", "Player_2"]
    );
    assert_eq!(saved.teams, before_teams);
    assert_eq!(
        team_names(&mut map, &saved.teams)[..2],
        ["teamPlayer_1", "teamPlayer_2"]
    );
    assert!(saved.needs_standard_scripts);

    assert!(map.sides.teams.is_empty());
    let kept = map.sides.sides.clone();
    assert_eq!(names(&mut map, &kept), ["Civilian"]);
    assert_eq!(
        ascii(&mut map, &kept[0].dict, "playerFaction").unwrap(),
        "FactionCivilian"
    );
}

#[test]
fn a_single_non_civilian_side_is_saved_and_kept() {
    let data = file(&[sides(2, &[side("", "FactionGLA")], &[], &[])]);
    let mut map = load(&data).unwrap();
    assert_eq!(map.sides.sides.len(), 1);
    let before = map.sides.sides.clone();

    let saved = map.sides.prepare_for_mp_or_skirmish(&mut map.name_keys);

    assert_eq!(saved.sides, before);
    assert_eq!(saved.sides.len(), 1);
    assert_eq!(map.sides.sides, before);
    let kept = map.sides.sides[0].dict.clone();
    assert_eq!(ascii(&mut map, &kept, "playerName").unwrap(), "");
    assert!(saved.needs_standard_scripts);
}

#[test]
fn scripts_and_groups_decide_whether_standard_scripts_are_needed() {
    let with_script = player_scripts(&[empty_list(), script_list(&[script("S")], &[])]);
    let mut map = load(&file(&[sides(
        2,
        &[side("", ""), side("Builder", "FactionAmerica")],
        &[],
        &[with_script],
    )]))
    .unwrap();
    let saved = map.sides.prepare_for_mp_or_skirmish(&mut map.name_keys);
    assert!(!saved.needs_standard_scripts);

    let empty = player_scripts(&[empty_list(), script_list(&[], &[])]);
    let mut map = load(&file(&[sides(
        2,
        &[side("", ""), side("Builder", "FactionAmerica")],
        &[],
        &[empty],
    )]))
    .unwrap();
    let saved = map.sides.prepare_for_mp_or_skirmish(&mut map.name_keys);
    assert!(saved.needs_standard_scripts);

    // `getScriptGroup() != NULL` counts even when the group has no script.
    let group = Body::default()
        .string("Group")
        .byte(0)
        .byte(1)
        .chunk("ScriptGroup", 2);
    let with_group = player_scripts(&[empty_list(), script_list(&[], &[group])]);
    let mut map = load(&file(&[sides(
        2,
        &[side("", ""), side("Builder", "FactionAmerica")],
        &[],
        &[with_group],
    )]))
    .unwrap();
    let saved = map.sides.prepare_for_mp_or_skirmish(&mut map.name_keys);
    assert!(!saved.needs_standard_scripts);
}

#[test]
fn civilian_sides_are_kept_and_ignored_by_the_script_check() {
    let scripts = player_scripts(&[
        empty_list(),
        script_list(&[script("CivilianScript")], &[]),
        empty_list(),
    ]);
    let data = file(&[sides(
        2,
        &[
            side("", ""),
            side("Civilian", "FactionCivilian"),
            side("Player_1", "FactionAmerica"),
        ],
        &[],
        &[scripts],
    )]);
    let mut map = load(&data).unwrap();
    let saved = map.sides.prepare_for_mp_or_skirmish(&mut map.name_keys);

    assert_eq!(names(&mut map, &saved.sides), ["", "Civilian", "Player_1"]);
    assert_eq!(saved.sides[1].scripts.as_ref().unwrap().scripts.len(), 1);
    assert!(saved.needs_standard_scripts);
    let kept = map.sides.sides.clone();
    assert_eq!(names(&mut map, &kept), ["Civilian"]);
}
