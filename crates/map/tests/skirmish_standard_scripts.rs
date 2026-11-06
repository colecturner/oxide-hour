// Tests for the standard skirmish scripts read by
// `SidesList::prepareForMP_or_Skirmish`; see reference/ea-SidesList.cpp.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_map::script::{ScriptGroup, ScriptList, ScriptTemplateKeys};
use iron_dunes_map::sides::SidesInfo;
use iron_dunes_map::skirmish_scripts::{
    merge_skirmish_scripts, parse_skirmish_scripts, SkirmishScripts,
};

const LABELS: &[&str] = &[
    "PlayerScriptsList",
    "ScriptList",
    "Script",
    "ScriptsPlayers",
    "ScriptTeams",
    "playerName",
    "teamName",
    "teamOwner",
    "playerFaction",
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
    fn string(mut self, value: &str) -> Self {
        self.0.extend((value.len() as u16).to_le_bytes());
        self.0.extend(value.as_bytes());
        self
    }
    fn bytes(mut self, data: &[u8]) -> Self {
        self.0.extend(data);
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
    // A chunk whose header ends the file is not parsed, so leave an
    // unparsed chunk last.
    out.extend(Body::default().int(0).chunk("Script", 1));
    out
}

/// A version 1 script with no conditions or actions.
fn script(name: &str) -> Vec<u8> {
    Body::default()
        .string(name)
        .string("comment")
        .string("")
        .string("")
        .bytes(&[1, 0, 0, 0, 0, 0])
        .chunk("Script", 1)
}

fn script_list(script_name: &str) -> Vec<u8> {
    Body::default()
        .bytes(&script(script_name))
        .chunk("ScriptList", 1)
}

fn player_scripts(names: &[&str]) -> Vec<u8> {
    let mut body = Body::default();
    for name in names {
        body = body.bytes(&script_list(name));
    }
    body.chunk("PlayerScriptsList", 1)
}

/// A version 2 `ScriptsPlayers` chunk: `readDicts`, `numNames`, then each
/// name and, when `readDicts` is nonzero, a discarded dictionary.
fn players_v2(names: &[&str], read_dicts: bool) -> Vec<u8> {
    let mut body = Body::default()
        .int(if read_dicts { 1 } else { 0 })
        .int(names.len() as i32);
    for (i, name) in names.iter().enumerate() {
        body = body.string(name);
        if read_dicts {
            let discard = format!("discard{i}");
            body = body.bytes(&Body::default().dict(&[("playerName", discard.as_str())]).0);
        }
    }
    body.chunk("ScriptsPlayers", 2)
}

/// A version 1 `ScriptsPlayers` chunk has no `readDicts` int.
fn players_v1(names: &[&str]) -> Vec<u8> {
    let mut body = Body::default().int(names.len() as i32);
    for name in names {
        body = body.string(name);
    }
    body.chunk("ScriptsPlayers", 1)
}

fn teams(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut body = Body::default();
    for (name, owner) in entries {
        body = body.bytes(
            &Body::default()
                .dict(&[("teamName", name), ("teamOwner", owner)])
                .0,
        );
    }
    body.chunk("ScriptTeams", 1)
}

fn ascii(dict: &Dict, name_keys: &mut NameKeyGenerator, name: &str) -> Option<Vec<u8>> {
    match dict.get(name_keys.name_to_key(name.as_bytes())) {
        Some(DictValue::AsciiString(value)) => Some(value.clone()),
        _ => None,
    }
}

fn side(name: &str, name_keys: &mut NameKeyGenerator, scripts: Option<ScriptList>) -> SidesInfo {
    let mut dict = Dict::default();
    dict.set(
        name_keys.name_to_key(b"playerName"),
        DictValue::AsciiString(name.as_bytes().to_vec()),
    );
    dict.set(
        name_keys.name_to_key(b"playerFaction"),
        DictValue::AsciiString(b"America".to_vec()),
    );
    SidesInfo {
        dict,
        build_list: Vec::new(),
        scripts,
    }
}

fn old_script_list() -> ScriptList {
    ScriptList {
        scripts: Vec::new(),
        groups: vec![ScriptGroup {
            name: b"Old".to_vec(),
            is_active: true,
            is_subroutine: false,
            scripts: Vec::new(),
        }],
    }
}

fn old_team(name_keys: &mut NameKeyGenerator) -> Dict {
    let mut team = Dict::default();
    team.set(
        name_keys.name_to_key(b"teamName"),
        DictValue::AsciiString(b"old".to_vec()),
    );
    team.set(
        name_keys.name_to_key(b"teamOwner"),
        DictValue::AsciiString(b"player0".to_vec()),
    );
    team
}

fn keys() -> (NameKeyGenerator, ScriptTemplateKeys) {
    let mut name_keys = NameKeyGenerator::default();
    let templates = ScriptTemplateKeys::new(&mut name_keys);
    (name_keys, templates)
}

#[test]
fn standard_scripts_replace_the_saved_scripts_and_teams() {
    let (mut name_keys, templates) = keys();
    let data = file(&[
        player_scripts(&["Build0", "Build1"]),
        players_v2(&["player0", "player1"], true),
        teams(&[("team0", "player0"), ("team1", "player1")]),
    ]);
    let known = vec![b"player0".to_vec(), b"player1".to_vec()];
    let parsed: SkirmishScripts =
        parse_skirmish_scripts(&data, &known, &mut name_keys, &templates).unwrap();

    assert_eq!(parsed.player_names, known);
    assert_eq!(parsed.teams.len(), 2);
    assert_eq!(parsed.script_lists.len(), 2);
    assert_eq!(parsed.script_lists[0].scripts[0].name, b"Build0");
    assert_eq!(parsed.script_lists[1].scripts[0].name, b"Build1");
    let names: Vec<_> = parsed
        .teams
        .iter()
        .map(|team| ascii(team, &mut name_keys, "teamName").unwrap())
        .collect();
    assert_eq!(names, [b"team0".to_vec(), b"team1".to_vec()]);
    let owners: Vec<_> = parsed
        .teams
        .iter()
        .map(|team| ascii(team, &mut name_keys, "teamOwner").unwrap())
        .collect();
    assert_eq!(owners, known);

    let mut sides = vec![
        side("player0", &mut name_keys, Some(old_script_list())),
        side("player1", &mut name_keys, None),
    ];
    let mut saved_teams = vec![old_team(&mut name_keys)];
    merge_skirmish_scripts(&mut sides, &mut saved_teams, &parsed);

    assert_eq!(saved_teams, parsed.teams);
    let first = sides[0].scripts.as_ref().unwrap();
    assert_eq!(first.scripts[0].name, b"Build0");
    assert!(first.groups.is_empty());
    let second = sides[1].scripts.as_ref().unwrap();
    assert_eq!(second.scripts[0].name, b"Build1");
    assert!(second.groups.is_empty());
}

#[test]
fn version_one_players_chunk_reads_names_without_dicts() {
    let (mut name_keys, templates) = keys();
    let data = file(&[
        player_scripts(&["Build0"]),
        players_v1(&["player0", "player1"]),
        teams(&[("team1", "player1")]),
    ]);
    let known = vec![b"player0".to_vec(), b"player1".to_vec()];
    let parsed = parse_skirmish_scripts(&data, &known, &mut name_keys, &templates).unwrap();

    assert_eq!(parsed.player_names, known);
    assert_eq!(parsed.teams.len(), 1);
    assert_eq!(
        ascii(&parsed.teams[0], &mut name_keys, "teamOwner"),
        Some(b"player1".to_vec())
    );
    assert_eq!(parsed.script_lists.len(), 1);
    assert_eq!(parsed.script_lists[0].scripts[0].name, b"Build0");
}

#[test]
fn teams_owned_by_an_unknown_player_are_dropped() {
    let (mut name_keys, templates) = keys();
    let data = file(&[
        player_scripts(&["Build0"]),
        players_v2(&["player0"], false),
        teams(&[
            ("team0", "player0"),
            ("teamNobody", "Nobody"),
            ("team1", "player0"),
        ]),
    ]);
    let known = vec![b"player0".to_vec()];
    let parsed = parse_skirmish_scripts(&data, &known, &mut name_keys, &templates).unwrap();

    let names: Vec<_> = parsed
        .teams
        .iter()
        .map(|team| ascii(team, &mut name_keys, "teamName").unwrap())
        .collect();
    assert_eq!(names, [b"team0".to_vec(), b"team1".to_vec()]);
    let owners: Vec<_> = parsed
        .teams
        .iter()
        .map(|team| ascii(team, &mut name_keys, "teamOwner").unwrap())
        .collect();
    assert_eq!(owners, [b"player0".to_vec(), b"player0".to_vec()]);
}

#[test]
fn script_lists_with_no_matching_side_are_dropped() {
    let (mut name_keys, templates) = keys();
    let data = file(&[
        player_scripts(&["Build0", "Build1", "Build2"]),
        players_v2(&["player0", "player1", "ghost"], false),
        teams(&[("team0", "player0")]),
    ]);
    let known = vec![b"player0".to_vec(), b"player1".to_vec()];
    let parsed = parse_skirmish_scripts(&data, &known, &mut name_keys, &templates).unwrap();
    assert_eq!(parsed.script_lists.len(), 3);
    assert_eq!(parsed.player_names.len(), 3);

    let mut sides = vec![
        side("player0", &mut name_keys, None),
        side("player1", &mut name_keys, None),
    ];
    let mut saved_teams = vec![old_team(&mut name_keys)];
    merge_skirmish_scripts(&mut sides, &mut saved_teams, &parsed);

    assert_eq!(sides.len(), 2);
    assert_eq!(
        sides[0].scripts.as_ref().unwrap().scripts[0].name,
        b"Build0"
    );
    assert_eq!(
        sides[1].scripts.as_ref().unwrap().scripts[0].name,
        b"Build1"
    );
    assert_eq!(saved_teams, parsed.teams);
}
