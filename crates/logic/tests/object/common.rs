//! Set-up shared by the object tests: a new game, its AI and update
//! accessors, frame runners, small W3D models and script builders.

use super::*;

pub(crate) fn kinds(object: &Object) -> Vec<ModuleKind> {
    object.modules.iter().map(|m| m.kind).collect()
}

pub(crate) fn helpers(names: &[Helper]) -> Vec<ModuleKind> {
    names.iter().map(|&h| ModuleKind::Helper(h)).collect()
}

/// The schedule as (frame, phase).
pub(crate) fn schedule(object: &Object, module: usize) -> Option<(u32, u32)> {
    let update = object.modules[module].update?;
    Some((update.next_call_frame(), update.phase()))
}

pub(crate) struct Game {
    pub(crate) data: GameData,
    pub(crate) players: PlayerList,
    pub(crate) teams: TeamFactory,
}

/// A new game with a neutral player and `Player_1` (observing when
/// `observer`), both America.
pub(crate) fn new_game(observer: bool) -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    sides.validate_sides(&mut keys).unwrap();
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    players.players[1].observer = observer;
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

pub(crate) fn ai(object: &Object, module: usize) -> &AiState {
    match &object.modules[module].state {
        ModuleState::Ai(state) => state,
        state => panic!("not an AI module: {state:?}"),
    }
}

/// Makes the named AI object for the player on frame 0, then runs the given
/// number of frames, checking it after it is made and after each frame; a
/// step that is not ported gives its frame and message.
pub(crate) fn run_frames(
    name: &[u8],
    frames: u32,
    check: impl Fn(&ObjectList, usize, u32),
) -> Result<(), (u32, String)> {
    run_frames_with(name, frames, |_| {}, check)
}

/// As `run_frames`, changing the players first.
pub(crate) fn run_frames_with(
    name: &[u8],
    frames: u32,
    setup: impl FnOnce(&mut PlayerList),
    check: impl Fn(&ObjectList, usize, u32),
) -> Result<(), (u32, String)> {
    run_frames_with_art(name, frames, setup, None, check)
}

/// [`run_frames_with`], with the art the asset manager loads.
pub(crate) fn run_frames_with_art(
    name: &[u8],
    frames: u32,
    setup: impl FnOnce(&mut PlayerList),
    art: Option<&std::cell::RefCell<ArtLibrary>>,
    check: impl Fn(&ObjectList, usize, u32),
) -> Result<(), (u32, String)> {
    run_frames_with_scripts(name, frames, setup, art, None, check)
}

/// [`run_frames_with_art`], with `Player_1`'s scripts running.
pub(crate) fn run_frames_with_scripts(
    name: &[u8],
    frames: u32,
    setup: impl FnOnce(&mut PlayerList),
    art: Option<&std::cell::RefCell<ArtLibrary>>,
    scripts: Option<ScriptList>,
    check: impl Fn(&ObjectList, usize, u32),
) -> Result<(), (u32, String)> {
    use oxide_hour_logic::frame::update_objects;
    use oxide_hour_logic::pathfind;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    setup(&mut players);
    let mut list = ObjectList::default();
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    if let Some(scripts) = &scripts {
        list.scripts = Some(oxide_hour_logic::script_engine::new_map(
            &teams,
            &mut keys,
            &mut random,
            &[None, Some(scripts)],
        ));
    }
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 1000,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art,
    };
    pathfind::new_map(&mut list, &ctx);
    let template = data.things.find_index(name).unwrap();
    let made = new_object(&mut list, &mut ctx, template, player, 0).unwrap();
    check(&list, made, ctx.frame);
    while ctx.frame < frames {
        let frame = ctx.frame;
        if let Err(e) = update_objects(&mut list, &mut ctx) {
            return Err((frame, e.to_string()));
        }
        check(&list, made, ctx.frame);
    }
    Ok(())
}

pub(crate) fn last_ai(object: &Object) -> &AiState {
    let module = object
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai(object, module)
}

/// A W3D file of one model and its tree, named `name`: a root, then
/// each bone on it with its translation and quaternion.
pub(crate) fn w3d_model(model: &str, bones: &[(&str, [f32; 3], [f32; 4])]) -> Vec<u8> {
    fn chunk(id: u32, sub: bool, data: &[u8]) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.extend((data.len() as u32 | if sub { 0x8000_0000 } else { 0 }).to_le_bytes());
        out.extend(data);
        out
    }
    fn name(s: &str, len: usize) -> Vec<u8> {
        let mut out = s.as_bytes().to_vec();
        out.resize(len, 0);
        out
    }
    let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let pivot = |n: &str, parent: u32, t: [f32; 3], q: [f32; 4]| {
        let mut out = name(n, 16);
        out.extend(parent.to_le_bytes());
        out.extend(floats(&t));
        out.extend(floats(&[0.0; 3]));
        out.extend(floats(&q));
        out
    };
    let mut pivots = vec![pivot(
        "ROOTTRANSFORM",
        u32::MAX,
        [0.0; 3],
        [0.0, 0.0, 0.0, 1.0],
    )];
    for &(n, t, q) in bones {
        pivots.push(pivot(n, 0, t, q));
    }
    let mut header = (4u32 << 16).to_le_bytes().to_vec();
    header.extend(name(model, 16));
    header.extend((pivots.len() as u32).to_le_bytes());
    header.extend(floats(&[0.0; 3]));
    let mut tree = chunk(0x101, false, &header);
    tree.extend(chunk(0x102, false, &pivots.concat()));
    let mut file = chunk(0x100, true, &tree);
    let mut header = (1u32 << 16).to_le_bytes().to_vec();
    header.extend(0u32.to_le_bytes());
    header.extend(name(model, 16));
    header.extend(name(model, 16));
    file.extend(chunk(0x700, true, &chunk(0x701, false, &header)));
    file
}

/// Art of one model, `Art\W3D\<model>.w3d`.
pub(crate) fn art_of(model: &str, w3d: Vec<u8>) -> std::cell::RefCell<ArtLibrary> {
    let file = format!("Art\\W3D\\{model}.w3d");
    std::cell::RefCell::new(ArtLibrary::new(move |name| {
        Ok(name
            .eq_ignore_ascii_case(file.as_bytes())
            .then(|| w3d.clone()))
    }))
}

/// A script parameter for tests: an integer, a real or a string.
pub(crate) fn int_parameter(int: i32) -> Parameter {
    Parameter {
        parameter_type: 0,
        initialized: true,
        int,
        real: 0.0,
        string: Vec::new(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

pub(crate) fn real_parameter(real: f32) -> Parameter {
    Parameter {
        real,
        ..int_parameter(0)
    }
}

pub(crate) fn name_parameter(name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..int_parameter(0)
    }
}

pub(crate) fn script(
    name: &[u8],
    conditions: Vec<Condition>,
    actions: Vec<ScriptAction>,
) -> Script {
    Script {
        name: name.to_vec(),
        comment: Vec::new(),
        condition_comment: Vec::new(),
        action_comment: Vec::new(),
        is_active: true,
        is_one_shot: false,
        easy: true,
        normal: true,
        hard: true,
        is_subroutine: false,
        delay_evaluation_seconds: 0,
        or_conditions: vec![conditions],
        actions,
        false_actions: Vec::new(),
    }
}

pub(crate) fn when(condition_type: i32, parameters: Vec<Parameter>) -> Condition {
    Condition {
        condition_type,
        parameters,
    }
}

pub(crate) fn then(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}
