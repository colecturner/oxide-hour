use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_map::logical::LogicalMap;
use oxide_hour_map::script::{
    Condition, Parameter, Script, ScriptAction, ScriptGroup, ScriptList, ScriptTemplateKeys,
    THIS_TEAM,
};
use oxide_hour_map::script_templates::{action, condition, parameter};
use std::io;

const LABELS: &[&str] = &[
    "SidesList",
    "PlayerScriptsList",
    "ScriptList",
    "Script",
    "ScriptAction",
    "playerName",
    "DEBUG_MESSAGE_BOX",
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
    fn string(mut self, value: &str) -> Self {
        self.0.extend((value.len() as u16).to_le_bytes());
        self.0.extend(value.as_bytes());
        self
    }
    fn name_key(self, label: &str) -> Self {
        self.int(id(label) << 8)
    }
    fn dict(mut self, pairs: &[(&str, &str)]) -> Self {
        self.0.extend((pairs.len() as u16).to_le_bytes());
        for (key, value) in pairs {
            self = self.int((id(key) << 8) | 3).string(value);
        }
        self
    }
    fn parameter(self, kind: i32, int: i32, string: &str) -> Self {
        self.int(kind).int(int).real(0.5).string(string)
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
    // An unparsed chunk last, so no chunk under test ends the file.
    out.extend(Body::default().int(0).chunk("Script", 1));
    out
}

fn parameter_value(kind: i32, string: &[u8]) -> Parameter {
    let mut value = Parameter::new(kind, 7);
    value.string = string.to_vec();
    value.real = 0.5;
    value
}

fn action_value(parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type: action::TEAM_ATTACK_NAMED,
        parameters,
    }
}

fn script(name: &[u8]) -> Script {
    Script {
        name: name.to_vec(),
        comment: b"comment".to_vec(),
        condition_comment: b"condition".to_vec(),
        action_comment: b"action".to_vec(),
        is_active: true,
        is_one_shot: false,
        easy: true,
        normal: false,
        hard: true,
        is_subroutine: false,
        delay_evaluation_seconds: 30,
        or_conditions: Vec::new(),
        actions: Vec::new(),
        false_actions: Vec::new(),
    }
}

/// The names and parameters `duplicateAndQualify` rewrites.
#[test]
fn duplicate_and_qualify_rewrites_script_and_parameter_names() {
    let parameters = || {
        vec![
            parameter_value(parameter::SIDE, b"player0"),
            parameter_value(parameter::SIDE, b"player1"),
            parameter_value(parameter::TEAM, b"Attackers"),
            parameter_value(parameter::TEAM, THIS_TEAM),
            parameter_value(parameter::SCRIPT, b"Build"),
            parameter_value(parameter::COUNTER, b"timer"),
            parameter_value(parameter::FLAG, b"flag"),
            parameter_value(parameter::SCRIPT_SUBROUTINE, b"sub"),
            parameter_value(parameter::INT, b"7"),
        ]
    };
    let mut build = script(b"Build");
    build.or_conditions = vec![vec![Condition {
        condition_type: condition::CONDITION_TRUE,
        parameters: parameters(),
    }]];
    build.actions = vec![action_value(parameters())];
    build.false_actions = vec![action_value(vec![parameter_value(
        parameter::SIDE,
        b"player0",
    )])];
    let group = ScriptGroup {
        name: b"Group".to_vec(),
        is_active: false,
        is_subroutine: true,
        scripts: vec![script(b"Sub")],
    };
    let list = ScriptList {
        scripts: vec![build],
        groups: vec![group],
    };

    // `new_player_name` is the slot's `pname`; only the skirmish side's
    // template name is qualified.
    let copy = list.duplicate_and_qualify(b"2", b"player02", b"player0");

    assert_eq!(copy.scripts[0].name, b"Build2");
    assert_eq!(copy.groups[0].name, b"Group2");
    assert_eq!(copy.groups[0].scripts[0].name, b"Sub2");
    let read = &copy.scripts[0];
    assert_eq!(read.comment, b"comment");
    assert_eq!(read.condition_comment, b"condition");
    assert_eq!(read.action_comment, b"action");
    assert_eq!(read.delay_evaluation_seconds, 30);
    assert_eq!(
        [
            read.is_active,
            read.is_one_shot,
            read.easy,
            read.normal,
            read.hard,
            read.is_subroutine
        ],
        [true, false, true, false, true, false]
    );
    let strings = |parameters: &[Parameter]| -> Vec<Vec<u8>> {
        parameters.iter().map(|p| p.string.clone()).collect()
    };
    let names: [&[u8]; 9] = [
        b"player0",
        b"player1",
        b"Attackers2",
        THIS_TEAM,
        b"Build2",
        b"timer2",
        b"flag2",
        b"sub2",
        b"7",
    ];
    let expected: Vec<Vec<u8>> = names.iter().map(|value| value.to_vec()).collect();
    assert_eq!(strings(&read.or_conditions[0][0].parameters), expected);
    assert_eq!(strings(&read.actions[0].parameters), expected);
    assert_eq!(
        strings(&read.false_actions[0].parameters),
        vec![b"player0".to_vec()]
    );
    // Non-string values and every parameter type are kept.
    assert_eq!(read.or_conditions[0][0].parameters[8].int, 7);
    assert_eq!(
        read.or_conditions[0][0].parameters[8].parameter_type,
        parameter::INT
    );
    assert_eq!(read.actions[0].parameters[1].real, 0.5);

    // The original list is untouched.
    assert_eq!(list.scripts[0].name, b"Build");
    assert_eq!(
        strings(&list.scripts[0].or_conditions[0][0].parameters),
        [
            b"player0".to_vec(),
            b"player1".to_vec(),
            b"Attackers".to_vec(),
            THIS_TEAM.to_vec(),
            b"Build".to_vec(),
            b"timer".to_vec(),
            b"flag".to_vec(),
            b"sub".to_vec(),
            b"7".to_vec(),
        ]
    );
    assert_eq!(list.groups[0].name, b"Group");
}

#[test]
fn side_parameters_change_only_for_the_qualified_template_player() {
    let mut side = parameter_value(parameter::SIDE, b"player0");
    side.qualify(b"2", b"player02", b"player0");
    assert_eq!(side.string, b"player0");

    // The qualifier is appended before the test, so an already qualified
    // name is not the template player.
    let mut already = parameter_value(parameter::SIDE, b"player02");
    already.qualify(b"2", b"player02", b"player0");
    assert_eq!(already.string, b"player02");

    let mut other = parameter_value(parameter::SIDE, b"player1");
    other.qualify(b"2", b"player02", b"player0");
    assert_eq!(other.string, b"player1");
}

/// The same qualification through the map chunk reader: the script's name
/// and its `SIDE` parameter are rewritten, and other values stay.
#[test]
fn qualification_applies_to_scripts_read_from_a_map() -> io::Result<()> {
    let debug = Body::default()
        .int(action::DEBUG_MESSAGE_BOX)
        .name_key("DEBUG_MESSAGE_BOX")
        .int(1)
        .parameter(parameter::SIDE, 0, "player0")
        .chunk("ScriptAction", 2);
    let build = Body::default()
        .string("Build")
        .string("comment")
        .string("")
        .string("")
        .bytes(&[1, 0, 1, 0, 1, 0])
        .int(30)
        .bytes(&debug)
        .chunk("Script", 2);
    let list = Body::default().bytes(&build).chunk("ScriptList", 1);
    let scripts = Body::default().bytes(&list).chunk("PlayerScriptsList", 1);
    let sides = Body::default()
        .int(1)
        .dict(&[("playerName", "")])
        .int(0)
        .int(0)
        .bytes(&scripts)
        .chunk("SidesList", 3);
    let data = file(&[sides]);
    let mut name_keys = NameKeyGenerator::default();
    let templates = ScriptTemplateKeys::new(&mut name_keys);
    let mut map = LogicalMap::new(name_keys, templates);
    map.load(&data)?;
    let read = map.sides.sides[0].scripts.as_ref().unwrap();
    let copy = read.duplicate_and_qualify(b"2", b"player02", b"player0");
    assert_eq!(read.scripts[0].name, b"Build");
    assert_eq!(read.scripts[0].actions[0].parameters[0].string, b"player0");
    assert_eq!(copy.scripts[0].name, b"Build2");
    assert_eq!(copy.scripts[0].actions[0].parameters[0].string, b"player0");
    assert_eq!(
        copy.scripts[0].actions[0].parameters[0].parameter_type,
        parameter::SIDE
    );
    Ok(())
}
