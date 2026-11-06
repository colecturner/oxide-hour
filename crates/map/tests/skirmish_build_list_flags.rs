// `BuildListInfo`'s automatic and priority flags: constructor defaults and
// the map chunk parser, which has no bits for either.
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_map::logical::LogicalMap;
use iron_dunes_map::script::ScriptTemplateKeys;
use iron_dunes_map::sides::BuildListInfo;
use std::io;

const LABELS: &[&str] = &[
    "SidesList",
    "PlayerScriptsList",
    "ScriptList",
    "Script",
    "playerName",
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
    // An unparsed chunk last, so the chunk under test does not end the file.
    out.extend(Body::default().int(0).chunk("Script", 1));
    out
}

fn load(data: &[u8]) -> io::Result<LogicalMap> {
    let mut name_keys = NameKeyGenerator::default();
    let templates = ScriptTemplateKeys::new(&mut name_keys);
    let mut map = LogicalMap::new(name_keys, templates);
    map.load(data)?;
    Ok(map)
}

/// One build entry, with the version 3 fields only on version 3.
fn build_entry(version: u16) -> Body {
    let body = Body::default()
        .string("Barracks")
        .string("AmericaBarracks")
        .real(10.0)
        .real(20.0)
        .real(30.0)
        .real(1.5)
        .byte(1)
        .int(7);
    if version >= 3 {
        body.string("OnBuilt").int(42).byte(0).byte(1).byte(0)
    } else {
        body
    }
}

/// A side with one build entry.
fn builder_side(version: u16) -> Body {
    Body::default()
        .dict(&[("playerName", "Builder")])
        .int(1)
        .bytes(&build_entry(version).0)
}

fn sides(version: u16, sides: &[Body], scripts: &[Vec<u8>]) -> Vec<u8> {
    let mut body = Body::default().int(sides.len() as i32);
    for side in sides {
        body = body.bytes(&side.0);
    }
    if version >= 2 {
        body = body.int(0);
    }
    body.bytes(&scripts.concat()).chunk("SidesList", version)
}

/// The map's only player, with its (empty) script list.
fn loaded(version: u16) -> LogicalMap {
    let scripts = Body::default()
        .bytes(&Body::default().chunk("ScriptList", 1))
        .chunk("PlayerScriptsList", 1);
    let data = file(&[sides(version, &[builder_side(version)], &[scripts])]);
    load(&data).unwrap()
}

fn assert_runtime_defaults(entry: &BuildListInfo) {
    assert_eq!(entry.object_id, 0);
    assert_eq!(entry.object_timestamp, 0);
    assert!(!entry.is_supply_building);
    assert_eq!(entry.desired_gatherers, 0);
    assert_eq!(entry.current_gatherers, 0);
    assert!(!entry.under_construction);
}

#[test]
fn the_constructor_defaults_match_the_original() {
    let entry = BuildListInfo::default();
    assert!(entry.automatically_build);
    assert!(!entry.priority_build);
    assert!(!entry.is_priority_build());

    let mut entry = BuildListInfo::default();
    entry.mark_priority_build();
    assert!(entry.priority_build);
    assert!(entry.is_priority_build());
}

#[test]
fn a_version_3_entry_keeps_every_field_and_the_default_flags() {
    let map = loaded(3);
    // Validation appends the neutral player.
    assert_eq!(map.sides.sides.len(), 2);
    let side = &map.sides.sides[0];
    assert_eq!(side.build_list.len(), 1);
    // The player scripts chunk still starts where the parser expects it.
    assert!(side.scripts.is_some());

    let entry = &side.build_list[0];
    assert_eq!(entry.building_name, b"Barracks");
    assert_eq!(entry.template_name, b"AmericaBarracks");
    assert_eq!(entry.location, [10.0, 20.0, 0.0]);
    assert_eq!(entry.angle, 1.5);
    assert!(entry.is_initially_built);
    assert_eq!(entry.num_rebuilds, 7);
    assert_eq!(entry.script, b"OnBuilt");
    assert_eq!(entry.health, 42);
    assert!(!entry.whiner);
    assert!(entry.unsellable);
    assert!(!entry.repairable);
    assert_runtime_defaults(entry);
    // The chunk has no bits for these; a map entry keeps the constructor's.
    assert!(entry.automatically_build);
    assert!(!entry.priority_build);
}

#[test]
fn version_1_and_2_entries_keep_the_default_flags() {
    for version in [1, 2] {
        let map = loaded(version);
        assert_eq!(map.sides.sides.len(), 2, "version {version}");
        let side = &map.sides.sides[0];
        assert_eq!(side.build_list.len(), 1, "version {version}");
        assert!(side.scripts.is_some(), "version {version}");

        let entry = &side.build_list[0];
        assert_eq!(entry.building_name, b"Barracks");
        assert_eq!(entry.template_name, b"AmericaBarracks");
        assert_eq!(entry.location, [10.0, 20.0, 0.0]);
        assert_eq!(entry.angle, 1.5);
        assert!(entry.is_initially_built);
        assert_eq!(entry.num_rebuilds, 7);
        // Fields added by version 3 keep the constructor's values.
        assert!(entry.script.is_empty());
        assert_eq!(entry.health, 100);
        assert!(entry.whiner);
        assert!(!entry.unsellable);
        assert!(entry.repairable);
        assert_runtime_defaults(entry);
        assert!(entry.automatically_build);
        assert!(!entry.priority_build);
    }
}
