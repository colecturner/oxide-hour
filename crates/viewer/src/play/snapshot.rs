//! The logic thread's picture of one frame for the window ([`Snapshot`]).
//!
//! Each logic frame [`snapshot`] reads the game state through `LiveFrame`
//! and builds everything the window draws or picks from: the objects as
//! [`PickObject`]s, model instances and their particle effects (through
//! [`Loaders`] and the client scene), selection flashes and tints,
//! radar blips, the command bar's buttons and the HUD's text. [`publish`]
//! hands it to the window through `Shared::status`, together with any
//! models and textures loaded for it. The window never reads the logic
//! directly.

use super::*;

/// One object as picking, the rings and the health bars see it.
#[derive(Debug, Clone)]
pub(super) struct PickObject {
    pub(super) id: ObjectId,
    pub(super) template: usize,
    pub(super) position: Vec3,
    /// The bounding sphere.
    pub(super) center: Vec3,
    pub(super) radius: f32,
    pub(super) height: f32,
    /// A structure's footprint (half extents and angle): a click picks it
    /// by this box, not by the sphere, which would also take every unit
    /// standing beside it.
    pub(super) footprint: Option<([f32; 2], f32)>,
    pub(super) own: bool,
    pub(super) enemy: bool,
    pub(super) selectable: bool,
    /// How the human stands to it (`isLocallyControlled`, else the
    /// relationship to its team).
    pub(super) relation: Relation,
    /// `PICK_TYPE_SELECTABLE`'s kinds: `KINDOF_SELECTABLE` or
    /// `KINDOF_ALWAYS_SELECTABLE`.
    pub(super) pick_selectable: bool,
    /// `Object::isSelectable`.
    pub(super) is_selectable: bool,
    /// `CanSelectDrawable(draw, FALSE)` less its GUI test.
    pub(super) can_select: bool,
    pub(super) structure: bool,
    pub(super) dozer: bool,
    pub(super) command_center: bool,
    /// `KINDOF_CAN_ATTACK`.
    pub(super) can_attack: bool,
    /// What `MSG_META_SELECT_ALL` leaves out: `KINDOF_DOZER`,
    /// `KINDOF_HARVESTER` and `KINDOF_IGNORES_SELECT_ALL`.
    pub(super) select_all_excluded: bool,
    /// The template the object's is reskinned from, or its own: what
    /// `ThingTemplate::isEquivalentTo` matches for E.
    pub(super) kin: usize,
    pub(super) under_construction: bool,
    /// `getConstructionPercent` while it is being built.
    pub(super) construction: Option<f32>,
    /// Health over maximum health.
    pub(super) health: f32,
    /// Not fogged or shrouded for the human, so the radar shows it.
    pub(super) on_radar: bool,
    /// `getHealthBoxDimensions`' width, `None` for `KINDOF_IGNORED_IN_GUI`.
    pub(super) health_box: Option<f32>,
    /// `getHealthBoxPosition`.
    pub(super) health_box_at: Vec3,
    /// `GeometryInfo::getCenterPosition`.
    pub(super) geometry_center: Vec3,
    /// Both the health and the maximum health are above zero.
    pub(super) has_health: bool,
    /// The body's `BODY_*` damage state.
    pub(super) damage_state: u8,
    /// Under construction, or disabled other than `DISABLED_HELD`: a blue
    /// health bar.
    pub(super) bar_blue: bool,
    /// `KINDOF_FORCEATTACKABLE`: no health bar.
    pub(super) force_attackable: bool,
    /// `OBJECT_STATUS_SOLD`.
    pub(super) sold: bool,
    /// The experience tracker's level.
    pub(super) veterancy: usize,
    /// `getAmmoPipShowingInfo`: the clip size and the rounds left.
    pub(super) ammo: Option<(i32, i32)>,
    /// What the `Anim2D` icons read.
    pub(super) icon: anim2d::Conditions,
    /// `drawAmmo`'s position, and its screen offset in pixels.
    pub(super) ammo_at: Vec3,
    pub(super) ammo_offset: f32,
    /// `getContainerPipsToShow` and the infantry riders, and
    /// `drawContained`'s position and screen offset.
    pub(super) contained: Option<(i32, i32, usize)>,
    pub(super) contained_at: Vec3,
    pub(super) contained_offset: f32,
}

/// The state after a frame.
pub(super) struct Snapshot {
    pub(super) frame: u32,
    /// Boxes, posed models, particles and the human's shroud.
    pub(super) drawn: PlayDrawn,
    pub(super) objects: Vec<PickObject>,
    /// The human's `m_currentSelection`, read from the logic.
    pub(super) selected: Vec<ObjectId>,
    /// The computer's objects and where they are.
    pub(super) computer: Vec<(ObjectId, Vec3)>,
    /// The first selected object's command bar, if it is the human's.
    pub(super) bar: Option<Bar>,
    /// `Drawable::s_fullAmmo` and `s_emptyAmmo`.
    pub(super) ammo_icons: [Option<icons::Icon>; 2],
    /// `SCPPipFull` and `SCPPipEmpty`.
    pub(super) pip_icons: [Option<icons::Icon>; 2],
    /// `Drawable::s_veterancyImage` for veteran, elite and heroic.
    pub(super) veterancy_icons: [Option<icons::Icon>; 3],
    /// The moused-over object's tooltip (`createMouseoverHint`).
    pub(super) tip: Option<mouse_tip::ObjectTip>,
    pub(super) money: u32,
    /// The human's `Energy::getProduction` and `getConsumption`.
    pub(super) power: (i32, i32),
    pub(super) power_bar: Option<Arc<power::PowerBar>>,
    /// The control bar's frame for the human's side.
    pub(super) chrome: Option<Arc<crate::chrome::Chrome>>,
    /// `InGameUI::m_idleWorkers` for the human: each idle dozer, in the
    /// order it went idle, with what a click on the idle worker button
    /// selects for it (the dozer, or its container) and where that is.
    pub(super) idle_workers: Vec<IdleWorker>,
    /// `InGameUI::postDraw`'s superweapon countdown lines.
    pub(super) superweapons: Vec<crate::superweapons::Row>,
    /// `InGameUI`'s floating text (the cash a deposit, a hack or a
    /// bounty pays), by world position.
    pub(super) floating: Vec<crate::world_text::WorldLabel>,
    pub(super) anims: Arc<anim2d::Library>,
    /// `ScoreScreen.wnd` and its rows, once the game is over or quit.
    pub(super) score_screen: Option<Arc<score::ScoreScreen>>,
    /// The game was quit from the quit menu (`exitQuitMenu`): its score
    /// screen comes up without an outcome.
    pub(super) exited: bool,
    pub(super) scores: Vec<score::Row>,
    /// `calculateAcademyAdvice`'s tips for the score screen's tactical
    /// analysis, as shown.
    pub(super) advice: Vec<String>,
    pub(super) placement: Option<Answer>,
    /// `Player::hasRadar` for the human.
    pub(super) has_radar: bool,
    /// `TheRadar->forceOn`: on for an observer, a replay's observer and a
    /// defeated local player (`VictoryConditions`, `startNewGame`).
    pub(super) radar_forced: bool,
    /// The observer's control bar (`m_isObserverCommandBar`): on while
    /// the local player is not active.
    pub(super) observer: Option<observer::View>,
    /// The observer's portrait and upgrade cameos of its selection.
    pub(super) observer_portrait: Option<controlbar::Portrait>,
    /// The human's shroud on the radar.
    pub(super) radar_shroud: RadarShroud,
    /// The radar's objects (`W3DRadar`'s overlay texture).
    pub(super) radar_overlay: crate::hud::HudTexture,
    pub(super) outcome: Option<Outcome>,
    /// The outcome's window (`Victorious.wnd`, `Defeat.wnd`).
    pub(super) end_screen: Option<Arc<endgame::EndScreen>>,
    /// The context clicks evaluated for this frame (`context.rs`).
    pub(super) events: Vec<context::Event>,
    /// What a click at the cursor would do.
    pub(super) hint: Hint,
    /// The selection's waypoint paths (`W3DWaypointBuffer`'s waypoint
    /// mode): each from the unit through its goal path's points left.
    pub(super) waypoints: Vec<Vec<Vec3>>,
    /// The selection's rally lines ([`rally_line::rally_line`]).
    pub(super) rallies: Vec<rally_line::RallyLine>,
    /// The models drawn with the rally lines (their `SCMNode` nodes and
    /// `ControlBar::showRallyPoint`'s `RallyPointMarker`) and with the
    /// waypoint paths (`SCMNode` at each waypoint), with their bones;
    /// `None` when the node model does not load.
    pub(super) path_models: Option<PathModels>,
    /// Defeated players, with their display names.
    pub(super) defeated: Vec<(usize, String)>,
    /// The middle of a laser being drawn, for the game test's picture.
    pub(super) laser: Option<[f32; 2]>,
    /// The human's rank, purchase window and shortcuts.
    pub(super) generals: Option<generals::Generals>,
    /// The display names and places of the structures the human's dozers
    /// finished this frame, for `DOZER:ConstructionComplete` and the
    /// radar's `RADAR_EVENT_CONSTRUCTION`.
    pub(super) built: Vec<(String, [f32; 2])>,
    /// The logic's selection-independent `markUIDirty` calls this frame
    /// ([`crate::ui_marks`]): any player's finished structure or new
    /// science, a capture, the local player's upgrades, a destroyed local
    /// special-power object.
    pub(super) ui_marks: u32,
    /// The human's message-line messages this frame, in order: finished
    /// upgrades (`ProductionUpdate`'s `UPGRADE:UpgradeComplete`) and the
    /// radar's attack notes (`Radar::tryUnderAttackEvent`).
    pub(super) messages: Vec<crate::audio::eva::UiNote>,
    /// `PopulateInGameDiplomacyPopup`'s rows; empty in a mission, which
    /// shows the briefing list instead.
    pub(super) diplomacy: Vec<diplomacy::Row>,
    /// Where `VIEW_COMMAND_CENTER` looks (`viewCommandCenter`).
    pub(super) home: Option<[f32; 2]>,
    /// The human's hero for `SELECT_HERO` (`iNeedAHero`), or its
    /// container, and where it is.
    pub(super) hero: Option<(ObjectId, Vec3)>,
    /// Where `VIEW_TEAMn` looks: the last live object of hotkey squad n.
    pub(super) team_views: [Option<Vec3>; 10],
    /// Every object's drawable, newest first (`TheGameClient`'s list).
    pub(super) drawables: Vec<input::DrawableRef>,
    /// `Radar::getLastEventLoc`.
    pub(super) last_radar_event: Option<[f32; 2]>,
    /// The radar events the logic raised since the last snapshot
    /// (`Radar::createEvent` / `tryEvent`), with or without audio.
    pub(super) radar: Vec<(crate::audio::eva::RadarEvent, [f32; 2])>,
    /// The client's script actions since the last snapshot the window
    /// took, by the client update that gave them.
    pub(super) script: Vec<(u64, script_ui::ScriptEvent)>,
    /// The client updates since the last snapshot the window took, with
    /// their logic frames: a frame frozen for a camera movement has many.
    /// Each client update's tick, logic frame and view filter draw.
    pub(super) script_ticks: Vec<(u64, u32, crate::view_fx::FilterDraw)>,
    /// The scripted camera's pose, counted, when the scripts moved it.
    pub(super) camera: Option<(u64, script_ui::ViewPose)>,
    /// The script counters, for the named timers.
    pub(super) counters: Vec<(Vec<u8>, i32)>,
    /// The local player's `getSkillPoints`, which a campaign carries to
    /// its next mission (`initSinglePlayer`).
    pub(super) rank_points: i32,
}

pub(super) fn kind_bit(name: &str) -> u128 {
    1 << KIND_OF_NAMES
        .iter()
        .position(|kind| *kind == name)
        .expect("a KindOf name")
}

pub(super) fn owner(ctx: &NewObjectContext<'_>, object: &Object) -> usize {
    let team = &ctx.teams.teams[object.team];
    ctx.teams.prototypes[team.prototype].owner
}

/// The worker's per-frame loaders and the client's scene.
pub(super) struct Loaders {
    pub(super) library: ModelLibrary,
    pub(super) images: ImageLoader,
    pub(super) scene: PlayScene,
    pub(super) text: generals::Text,
    pub(super) ammo_place: icons::AmmoPipPlace,
    /// The `Anim2D` icon templates.
    pub(super) anims: Arc<anim2d::Library>,
    /// The computer's `skirmishDifficulty`, which names its slot.
    pub(super) difficulty: i32,
    /// Each player's name as the game shows it, made on the first frame.
    pub(super) names: Option<Vec<String>>,
    /// `ScoreScreen.wnd`, loaded when the game ends.
    pub(super) score_screen: Option<Option<Arc<score::ScoreScreen>>>,
    /// The score screen's academy tips, chosen once as it comes up.
    pub(super) advice: Option<Vec<String>>,
    /// The human's side's power meter, loaded on the first frame.
    pub(super) power_bar: Option<Option<Arc<power::PowerBar>>>,
    /// The human's side's control bar frame, loaded on the first frame.
    pub(super) chrome: Option<Option<Arc<crate::chrome::Chrome>>>,
    /// `--replay`: the client's selection, set by the start alone.
    pub(super) replay_selection: Option<Option<Vec<ObjectId>>>,
    /// `--replay-selects`: the client's selection as the recorded
    /// selections would make it with `affectClient` on, and how much of
    /// the logic's log it has taken.
    pub(super) client_selects: Option<(usize, Option<Vec<ObjectId>>)>,
    /// The players whose defeat the game never tells: defeated by frame 1,
    /// or before the client's first look. `None` until that look.
    pub(super) defeat_untold: Option<Vec<usize>>,
    /// `InGameUI::m_idleWorkers` for the human, oldest first: `addIdleWorker`
    /// appends a dozer as it goes idle, `removeIdleWorker` drops it.
    pub(super) idle_workers: Vec<ObjectId>,
    /// `InGameUI::m_superweapons`.
    pub(super) superweapons: crate::superweapons::Superweapons,
    /// `InGameUI::m_floatingTextList`, and the logic frame whose cash it
    /// last took (a frame's snapshot can be taken twice).
    pub(super) floating: Option<crate::world_text::FloatingTexts>,
    pub(super) floating_frame: Option<u32>,
    /// The superweapon-ready EVA lines the last snapshot raised, for the
    /// next frame's `Eva::update`.
    pub(super) superweapon_eva: Vec<&'static str>,
    /// `InGameUI::m_radiusCursors`, and each one's decal texture as loaded.
    pub(super) radius_cursors: crate::radius_cursor::Templates,
    pub(super) radius_textures: HashMap<usize, Option<u32>>,
    /// `GameData`'s selection flash and each drawable's flash.
    pub(super) selection_flash: (f32, bool),
    pub(super) flashes: HashMap<ObjectId, TintEnvelope>,
    pub(super) was_selected: HashSet<ObjectId>,
    /// Each outcome's window, loaded when the game ends.
    pub(super) end_screens: HashMap<Outcome, Option<Arc<endgame::EndScreen>>>,
    /// A single player mission: its scripts decide it, and its score
    /// screen shows the local player alone.
    pub(super) campaign: bool,
    /// The radar's copy of the human's shroud.
    pub(super) radar_shroud: radar::RadarShroudState,
    /// The radar's objects as last drawn, and the refresh that drew them.
    pub(super) radar_overlay: Option<(u32, crate::hud::HudTexture)>,
    /// `TheGameInfo`'s slots, for the player list; empty in a mission.
    pub(super) slots: Vec<iron_dunes_formats::game_info::GameSlot>,
    /// The structures under construction last frame.
    pub(super) building: HashSet<ObjectId>,
    /// Last frame's state for the logic's `markUIDirty` calls.
    pub(super) ui_watch: crate::ui_marks::UiMarkWatch,
    /// The local player when the snapshot shows another's view (the
    /// player observer), else none.
    pub(super) local_player: Option<usize>,
    /// The observer bar's lists, and whether the loaded chrome is the
    /// observer's scheme.
    pub(super) observer: crate::observer::Builder,
    pub(super) chrome_observer: bool,
}

/// `OBJECT_STATUS_STEALTHED`, `_DETECTED`, `_IS_CARBOMB` and `_DISGUISED`.
pub(super) const STATUS_STEALTHED: u128 = 1 << 16;
pub(super) const STATUS_DETECTED: u128 = 1 << 17;
pub(super) const STATUS_IS_CARBOMB: u128 = 1 << 28;
pub(super) const STATUS_DISGUISED: u128 = 1 << 43;

/// `Drawable::m_selectionFlashEnvelope`, a `TintEnvelope` with no
/// sustain: from the current colour to the peak over the attack frames,
/// then back to nothing by a quarter of the peak each update.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct TintEnvelope {
    pub(super) attack_rate: [f32; 3],
    pub(super) decay_rate: [f32; 3],
    pub(super) peak: [f32; 3],
    pub(super) current: [f32; 3],
    /// 0 rest, 1 attack, 2 decay.
    pub(super) state: u8,
    pub(super) affect: bool,
}

/// `TintEnvelope`'s `FADE_RATE_EPSILON`.
pub(super) const FADE_RATE_EPSILON: f32 = 0.001;

pub(super) fn length(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

impl TintEnvelope {
    /// `TintEnvelope::play`, as `flashAsSelected` calls it.
    pub(super) fn play(&mut self, peak: [f32; 3], attack: u32, decay: u32) {
        self.peak = peak;
        let attack = 1.0 / attack.max(1) as f32;
        let decay = -1.0 / decay.max(1) as f32;
        let delta = std::array::from_fn(|i| self.current[i] - peak[i]);
        self.attack_rate = std::array::from_fn(|i| (peak[i] - self.current[i]) * attack);
        self.decay_rate = peak.map(|c| c * decay);
        self.state = 1;
        self.affect = true;
        if length(delta) <= FADE_RATE_EPSILON {
            // Sustaining with no sustain frames releases to the decay.
            self.state = 2;
        }
    }

    /// `TintEnvelope::update`, each `Drawable::updateDrawable`.
    pub(super) fn update(&mut self) {
        match self.state {
            2 => {
                if length(self.decay_rate) > length(self.current)
                    || length(self.current) <= FADE_RATE_EPSILON
                {
                    self.state = 0;
                    self.affect = false;
                } else {
                    for i in 0..3 {
                        self.current[i] += self.decay_rate[i];
                    }
                    self.affect = true;
                }
            }
            1 => {
                let delta: [f32; 3] = std::array::from_fn(|i| self.current[i] - self.peak[i]);
                if length(self.attack_rate) > length(delta) || length(delta) <= FADE_RATE_EPSILON {
                    self.state = 2;
                } else {
                    for i in 0..3 {
                        self.current[i] += self.attack_rate[i];
                    }
                    self.affect = true;
                }
            }
            _ => {
                self.current = [0.0; 3];
                self.affect = false;
            }
        }
    }
}

/// `Drawable::onSelected`'s `flashAsSelected` and the envelopes' updates
/// before the frame's draw: white, or the house colour with
/// `SelectionFlashHouseColor`, saturated (`saturateRGB`: by the factor,
/// less half of it), which `W3DScene` adds to the drawable's lights.
/// The logic's own `flashAsSelected` calls of the frame just run (a
/// defector's ticks, a captured building's, a sabotaged building) start
/// first: the drawables update their envelopes in the client update after
/// that logic update.
pub(super) fn selection_flash(
    loaders: &mut Loaders,
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    selected: &[ObjectId],
    drawn: &mut PlayDrawn,
) {
    let (factor, house) = loaders.selection_flash;
    let saturate = |c: [f32; 3]| c.map(|c| c * factor - factor * 0.5);
    for event in &list.fx_events.0 {
        let iron_dunes_logic::fx_events::FxEvent::Flash { object, colour } = *event else {
            continue;
        };
        let Some(index) = list.find(object) else {
            continue;
        };
        use iron_dunes_logic::fx_events::FlashColour;
        let peak = match colour {
            FlashColour::White => [1.0; 3],
            FlashColour::Selection if house => {
                saturate(crate::watch3d::house_colour(ctx, &list.objects[index]))
            }
            FlashColour::Selection => saturate([1.0; 3]),
            FlashColour::HouseOf(by) => {
                let by = list.find(by).unwrap_or(index);
                saturate(crate::watch3d::house_colour(ctx, &list.objects[by]))
            }
        };
        loaders.flashes.entry(object).or_default().play(peak, 0, 4);
    }
    for envelope in loaders.flashes.values_mut() {
        envelope.update();
    }
    loaders.flashes.retain(|_, e| e.affect || e.state != 0);
    let mut peaks: HashMap<ObjectId, [f32; 3]> = HashMap::new();
    for (m, &owner) in drawn.models.iter().zip(&drawn.owners) {
        peaks.entry(list.objects[owner].id).or_insert(m.house);
    }
    for &id in selected {
        if loaders.was_selected.contains(&id) {
            continue;
        }
        let colour = if house {
            peaks.get(&id).copied().unwrap_or([1.0; 3])
        } else {
            [1.0; 3]
        };
        let peak = colour.map(|c| c * factor - factor * 0.5);
        loaders.flashes.entry(id).or_default().play(peak, 0, 4);
    }
    loaders.was_selected = selected.iter().copied().collect();
    if loaders.flashes.is_empty() {
        return;
    }
    for (m, &owner) in drawn.models.iter_mut().zip(&drawn.owners) {
        if let Some(e) = loaders.flashes.get(&list.objects[owner].id) {
            if e.affect {
                m.tint = e.current;
            }
        }
    }
}

/// The pending command's radius cursor at `position`
/// (`InGameUI::setRadiusCursor` and `handleRadiusCursor`), sized afresh
/// each frame from its source object: the bar's object, or a shortcut's
/// most ready one.
pub(super) fn radius_cursor_decal(
    frame: &LiveFrame<'_, '_>,
    fs: &mut FileSystem,
    loaders: &mut Loaders,
    pending: Pending,
    position: [f32; 2],
) -> Option<crate::render3d::Decal> {
    let (library, textures) = (&mut loaders.library, &mut loaders.radius_textures);
    crate::radius_cursor::for_pending(
        frame.list,
        frame.ctx,
        frame.human,
        frame.height_map,
        &loaders.radius_cursors,
        pending,
        position,
        |cursor, name| {
            *textures
                .entry(cursor)
                .or_insert_with(|| library.texture(fs, name))
        },
    )
}

pub(super) fn snapshot(
    frame: &mut LiveFrame<'_, '_>,
    fs: &mut FileSystem,
    loaders: &mut Loaders,
    query: Option<Query>,
    aim: Option<(Pending, [f32; 2])>,
    exited: bool,
) -> Snapshot {
    let (list, ctx) = (&*frame.list, &*frame.ctx);
    loaders
        .scene
        .step(list, ctx, fs, &mut loaders.library, frame.human);
    let mut drawn = loaders.scene.draw(list, ctx, &loaders.library, frame.human);
    if let Some((pending, position)) = aim {
        drawn
            .decals
            .extend(radius_cursor_decal(frame, fs, loaders, pending, position));
    }
    let selectable = kind_bit("SELECTABLE");
    let always_selectable = kind_bit("ALWAYS_SELECTABLE");
    let unselectable_status = iron_dunes_logic::death::status_bit("UNSELECTABLE")
        | iron_dunes_logic::death::status_bit("MASKED");
    let structure = kind_bit("STRUCTURE");
    let dozer = kind_bit("DOZER");
    let command_center = kind_bit("COMMANDCENTER");
    let always_visible = kind_bit("ALWAYS_VISIBLE");
    let capturable = kind_bit("CAPTURABLE");
    let can_attack = kind_bit("CAN_ATTACK");
    let select_all_excluded =
        kind_bit("DOZER") | kind_bit("HARVESTER") | kind_bit("IGNORES_SELECT_ALL");
    let sphere_geometry = GEOMETRY_NAMES.iter().position(|n| *n == "SPHERE");
    let ignored_in_gui = kind_bit("IGNORED_IN_GUI");
    let force_attackable = kind_bit("FORCEATTACKABLE");
    let mob_nexus = kind_bit("MOB_NEXUS");
    let vehicle = kind_bit("VEHICLE");
    let huge_vehicle = kind_bit("HUGE_VEHICLE");
    let no_heal_icon = kind_bit("NO_HEAL_ICON");
    let place = loaders.ammo_place;
    let slotted = !loaders.slots.is_empty();
    if loaders.names.is_none()
        && (loaders.campaign || loaders.replay_selection.is_some() || slotted)
    {
        // A mission's players keep the map's display names. A game of
        // slots (a LAN game, the shell's skirmish, a replay) names every
        // player by its slot: `startNewGame` sets each `playerDisplayName`
        // to `GameSlot::getName` (GameLogic.cpp:1340), the LAN name of a
        // human and "Easy Army" and so on of a computer, which every
        // client shows alike.
        let names = ctx.players.players.iter();
        let names = names.map(|p| String::from_utf16_lossy(&p.display_name));
        loaders.names = Some(names.collect());
    }
    if loaders.names.is_none() {
        let names = player_names(
            ctx,
            frame.human,
            frame.computer,
            loaders.difficulty,
            &loaders.text,
        );
        loaders.names = Some(names);
    }
    let names = loaders.names.clone().unwrap_or_default();
    let names = &names;
    let human = ctx.players.players.get(frame.human);
    let rank_points = human.map_or(0, |p| p.skill_points);
    let mut objects = Vec::new();
    let mut computer = Vec::new();
    // The radar's two lists, the human's own objects last: (priority,
    // newest first, the blip).
    let mut radar_blips: [Vec<(u8, std::cmp::Reverse<ObjectId>, Blip)>; 2] = Default::default();
    for &index in &list.registered {
        let o = &list.objects[index];
        if o.status & OBJECT_STATUS_DESTROYED != 0 || o.contained_by.is_some() {
            continue;
        }
        let thing = &ctx.things.templates[o.template];
        let kind = thing.kind_of;
        let who = owner(ctx, o);
        if who == frame.computer {
            computer.push((o.id, o.position));
        }
        // A drawable the local player does not see (fogged, shrouded or
        // stealthed) is neither drawn nor picked (`pickDrawable` casts
        // against shown render objects only), nor on the radar
        // (`isTemporarilyHidden`, `getShroudedStatus`), nor given icons.
        if !loaders.scene.shown(o.id) {
            continue;
        }
        let own = who == frame.human;
        let relationship = human.map(|p| p.get_relationship(ctx.teams, o.team));
        let enemy = !own && relationship == Some(Relationship::Enemies);
        let relation = match relationship {
            _ if own => Relation::Mine,
            Some(Relationship::Allies) => Relation::Ally,
            Some(Relationship::Enemies) => Relation::Enemy,
            _ => Relation::Neutral,
        };
        let is_selectable = iron_dunes_logic::dispatch::selection::is_selectable(list, ctx, index);
        let can_select = select_rules::can_select(
            &select_rules::Selectability {
                effectively_dead: o.effectively_dead,
                always_selectable: kind & always_selectable != 0,
                selectable_kind: kind & selectable != 0,
                force_attackable: kind & force_attackable != 0,
                // Shown, as the loop's `shown` test made sure.
                hidden: false,
                structure: kind & structure != 0,
                unselectable_status: o.status & unselectable_status != 0,
                is_selectable,
                mine: own,
            },
            false,
        );
        let g = &o.geometry;
        let height = if Some(g.geometry_type) == sphere_geometry {
            2.0 * g.major_radius
        } else {
            g.height
        };
        let max = iron_dunes_logic::body::max_health(o);
        let hp = iron_dunes_logic::body::health(o);
        let p = o.position;
        let top = iron_dunes_logic::collide::max_height_above_position(g);
        let bounding = icons::bounding_sphere_radius(
            GEOMETRY_NAMES.get(g.geometry_type).copied().unwrap_or(""),
            g.major_radius,
            g.minor_radius,
            g.height,
        );
        let center_z = if Some(g.geometry_type) == sphere_geometry {
            0.0
        } else {
            g.height * 0.5
        };
        // `getIndicatorColor`: the controlling player's colour as it is
        // (a white civilian player stays white on the radar), else black.
        let rgb = ctx.players.players.get(who).map_or([0, 0, 0], |p| {
            let c = p.color;
            [(c >> 16) as u8, (c >> 8) as u8, c as u8]
        });
        let on_radar = radar::object_visible(list, index, frame.human, kind & always_visible != 0);
        // `Radar::addObject` takes what `Object::getRadarPriority` puts on
        // the radar; `renderObjectList` skips the fogged and shrouded, a
        // local-only unit not the human's, and an enemy's stealthed
        // object undetected and undisguised, and twinkles the stealthed.
        let mut priority = thing.radar_priority;
        if priority == radar::RADAR_PRIORITY_INVALID
            && (iron_dunes_logic::partition::is_garrisonable(list, ctx, index)
                || kind & capturable != 0)
        {
            priority = radar::RADAR_PRIORITY_STRUCTURE;
        }
        if o.status & STATUS_IS_CARBOMB != 0 {
            priority = radar::RADAR_PRIORITY_UNIT;
        }
        let stealthed = o.status & STATUS_STEALTHED != 0;
        let unseen_stealth =
            stealthed && enemy && o.status & (STATUS_DETECTED | STATUS_DISGUISED) == 0;
        if on_radar
            && priority > radar::RADAR_PRIORITY_NOT_ON_RADAR
            && !(priority == radar::RADAR_PRIORITY_LOCAL_UNIT_ONLY && !own)
            && !unseen_stealth
        {
            let alpha = if stealthed {
                radar::stealth_alpha(ctx.frame)
            } else {
                255
            };
            radar_blips[usize::from(own)].push((
                priority,
                std::cmp::Reverse(o.id),
                Blip {
                    position: [o.position[0], o.position[1]],
                    colour: [rgb[0], rgb[1], rgb[2], alpha],
                },
            ));
        }
        objects.push(PickObject {
            id: o.id,
            template: o.template,
            position: p,
            center: [p[0], p[1], p[2] + height / 2.0],
            radius: g.major_radius.max(height / 2.0).max(3.0),
            height,
            footprint: (kind & structure != 0).then(|| {
                let across = if g.geometry_type == GEOMETRY_BOX {
                    g.minor_radius
                } else {
                    g.major_radius
                };
                ([g.major_radius, across], o.orientation)
            }),
            own,
            enemy,
            selectable: kind & selectable != 0,
            relation,
            pick_selectable: kind & (selectable | always_selectable) != 0,
            is_selectable,
            can_select,
            structure: kind & structure != 0,
            dozer: kind & dozer != 0,
            command_center: kind & command_center != 0,
            can_attack: kind & can_attack != 0,
            select_all_excluded: kind & select_all_excluded != 0,
            kin: thing
                .reskinned_from
                .as_deref()
                .and_then(|n| ctx.things.find_index(n))
                .unwrap_or(o.template),
            under_construction: o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0,
            construction: (o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0)
                .then_some(o.construction_percent.clamp(0.0, 100.0)),
            health: if max > 0.0 {
                (iron_dunes_logic::body::health(o) / max).clamp(0.0, 1.0)
            } else {
                1.0
            },
            on_radar,
            health_box: icons::health_box_width(
                g.major_radius,
                g.minor_radius,
                kind & ignored_in_gui != 0,
            ),
            health_box_at: [
                p[0],
                p[1],
                p[2] + icons::health_box_lift(top, kind & mob_nexus != 0),
            ],
            geometry_center: [p[0], p[1], p[2] + center_z],
            has_health: max != 0.0 && hp != 0.0,
            damage_state: damage_state(o),
            bar_blue: o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0
                || (o.disabled_mask != 0 && o.disabled_mask & DISABLED_HELD == 0),
            force_attackable: kind & force_attackable != 0,
            sold: o.status & OBJECT_STATUS_SOLD != 0,
            veterancy: o.veterancy_level,
            ammo: own.then(|| ammo_pips(o, ctx)).flatten(),
            icon: icon_conditions(
                o,
                list,
                ctx,
                IconKinds {
                    structure: kind & structure != 0,
                    vehicle: kind & vehicle != 0,
                    huge_vehicle: kind & huge_vehicle != 0,
                    no_heal_icon: kind & no_heal_icon != 0,
                    own,
                },
            ),
            ammo_at: [
                p[0] + place.world[0],
                p[1] + place.world[1],
                p[2] + place.world[2] + top,
            ],
            ammo_offset: place.screen_y * bounding,
            contained: own
                .then(|| iron_dunes_logic::client::container_pips(list, ctx, index))
                .flatten(),
            contained_at: [
                p[0] + place.container_world[0],
                p[1] + place.container_world[1],
                p[2] + place.container_world[2] + top,
            ],
            contained_offset: place.container_screen_y * bounding,
        });
    }
    // `InGameUI::getIdleWorkerCount`: the dozers `DozerPrimaryIdleState`
    // lists while their AI is idle.
    let idle_now: Vec<ObjectId> = list
        .objects
        .iter()
        .filter(|o| {
            !o.effectively_dead
                && ctx.things.templates[o.template].kind_of & dozer != 0
                && owner(ctx, o) == frame.human
                && o.modules.iter().rev().find_map(|m| match &m.state {
                    ModuleState::Ai(ai) => {
                        Some(ai.dozer.as_ref().is_some_and(|d| d.is_marked_as_idle))
                    }
                    _ => None,
                }) == Some(true)
        })
        .map(|o| o.id)
        .collect();
    loaders.idle_workers.retain(|id| idle_now.contains(id));
    for id in idle_now {
        if !loaders.idle_workers.contains(&id) {
            loaders.idle_workers.push(id);
        }
    }
    let idle_workers: Vec<IdleWorker> = loaders
        .idle_workers
        .iter()
        .filter_map(|&id| {
            let index = list.find(id)?;
            let shown = &list.objects[list.objects[index].contained_by.unwrap_or(index)];
            Some(IdleWorker {
                id,
                select: shown.id,
                position: shown.position,
            })
        })
        .collect();
    let superweapons = {
        let local = ctx.players.players.get(frame.human);
        let text = &loaders.text;
        let shown = loaders.superweapons.update(
            list,
            ctx,
            &|label| text.fetch_shown(label),
            &|player, team| {
                use crate::superweapons::ReadyOwner;
                if player == frame.human {
                    ReadyOwner::Own
                } else if local
                    .is_some_and(|p| p.get_relationship(ctx.teams, team) == Relationship::Enemies)
                {
                    ReadyOwner::Enemy
                } else {
                    ReadyOwner::Ally
                }
            },
        );
        for (kind, whose) in shown.ready {
            if let Some(name) = crate::superweapons::ready_message(kind, whose) {
                loaders.superweapon_eva.push(name);
            }
        }
        shown.rows
    };
    // `addFloatingText` for the frame's cash, then `updateFloatingText`.
    let floating = {
        let text = &loaders.text;
        let texts = loaders.floating.get_or_insert_with(|| {
            crate::world_text::FloatingTexts::new(text.fetch(b"GUI:AddCash"))
        });
        if loaders.floating_frame != Some(ctx.frame) {
            loaders.floating_frame = Some(ctx.frame);
            texts.step(list, Some(frame.human), ctx.frame);
        }
        let mut labels = Vec::new();
        texts.labels(&mut labels);
        labels
    };
    let mut selected: Vec<ObjectId> = list
        .selections
        .current(frame.human)
        .map(|s| s.ids().to_vec())
        .unwrap_or_default();
    // `ReplayObserver` has no records, so its group is the clicks alone:
    // `TheInGameUI`'s selection.
    let watching = human.is_some_and(|p| p.observer);
    if let Some(kept) = loaders.replay_selection.as_mut().filter(|_| !watching) {
        // Playback: the recorded selection messages change the logic's
        // groups, not `TheInGameUI`'s selection, which keeps what the
        // start selected (each player's command center) less the dead.
        let kept = kept.get_or_insert_with(|| selected.clone());
        kept.retain(|&id| list.find(id).is_some());
        selected = kept.clone();
    }
    if let Some((taken, client)) = loaders.client_selects.as_mut().filter(|_| !watching) {
        // `selectObject` with `affectClient` for the local player:
        // `deselectAllDrawables` on a new selection, then
        // `selectDrawable`, which puts a drawable not yet selected at the
        // front of `m_selectedDrawables`. The recorded deselections leave
        // the client alone (retail's selection cave only hooks
        // `selectObject`); the logic's own `deselectObject(..., TRUE)`
        // (a slow death, a collapse, an unmanned vehicle, a sale)
        // deselects the drawable whoever the local player is.
        let client = client.get_or_insert_with(|| selected.clone());
        let log = list.selections.client_log.as_deref().unwrap_or_default();
        for select in log.iter().skip(*taken) {
            if select.deselect {
                client.retain(|&id| id != select.id);
                continue;
            }
            if select.player != frame.human {
                continue;
            }
            if select.new_selection {
                client.clear();
            }
            if !client.contains(&select.id) {
                client.insert(0, select.id);
            }
        }
        *taken = log.len().max(*taken);
        // `disregardDrawable` for a destroyed drawable, and
        // `updateHiddenStatus` for one an enclosing container hides
        // (`OpenContain::addOrRemoveObjFromWorld`; `GarrisonContain::
        // onContaining` deselects its riders too).
        client.retain(|&id| {
            list.find(id)
                .is_some_and(|i| !iron_dunes_logic::contain::is_enclosed_rider(list, ctx, i))
        });
        selected = client.clone();
    }
    selection_flash(loaders, list, ctx, &selected, &mut drawn);
    let first = selected
        .first()
        .and_then(|&id| list.find(id))
        .filter(|&i| owner(ctx, &list.objects[i]) == frame.human);
    // `Energy::getProduction` is zero while the power is sabotaged.
    let (money, power) = human.map_or((0, (0, 0)), |p| {
        let production = if ctx.frame < p.power_sabotaged_till_frame {
            0
        } else {
            p.energy_production
        };
        (p.money, (production, p.energy_consumption))
    });
    let power_bar = loaders
        .power_bar
        .get_or_insert_with(|| {
            let side = human.map_or(String::new(), |p| {
                String::from_utf8_lossy(&p.side).into_owned()
            });
            power::PowerBar::load(fs, &mut loaders.images, &side).map(Arc::new)
        })
        .clone();
    // `setControlBarSchemeByPlayer`: a local player not active (an
    // observer, or one `killPlayer` has defeated) gets the observer's bar,
    // under `FactionObserver`'s scheme.
    let local = loaders.local_player.unwrap_or(frame.human);
    let observer_bar = ctx
        .players
        .players
        .get(local)
        .is_some_and(|p| p.observer || p.is_player_dead);
    if observer_bar != loaders.chrome_observer {
        loaders.chrome_observer = observer_bar;
        loaders.chrome = None;
    }
    let chrome = loaders
        .chrome
        .get_or_insert_with(|| {
            let side = if observer_bar {
                "Observer".to_owned()
            } else {
                human.map_or(String::new(), |p| {
                    String::from_utf8_lossy(&p.side).into_owned()
                })
            };
            let shortcuts = human
                .and_then(|p| p.template)
                .map(|t| {
                    ctx.player_templates.templates[t]
                        .special_power_shortcut_win_name
                        .clone()
                })
                .unwrap_or_default();
            crate::chrome::Chrome::load(fs, &mut loaders.images, &loaders.text, &side, &shortcuts)
                .map(|mut c| {
                    if let Some(h) = &mut c.help_popup {
                        h.resolve(ctx.commands);
                    }
                    Arc::new(c)
                })
        })
        .clone();
    let placement = query.map(|q| placement::answer(q, list, ctx, fs, &mut loaders.library));
    let has_radar = human.is_some_and(|p| p.has_radar());
    let observer = observer_bar.then(|| {
        loaders.observer.update(
            list,
            ctx,
            &loaders.slots,
            names,
            &loaders.text,
            &mut loaders.images,
            fs,
        )
    });
    let outcome = if loaders.campaign {
        endgame::script_outcome(list.scripts.as_deref())
    } else {
        endgame::outcome(
            ctx.players.single_alliance_remaining,
            ctx.players
                .is_defeated
                .get(frame.human)
                .copied()
                .unwrap_or(false),
        )
    };
    let end_screen = outcome.and_then(|o| {
        let images = &mut loaders.images;
        loaders
            .end_screens
            .entry(o)
            .or_insert_with(|| endgame::EndScreen::load(o, fs, images).map(Arc::new))
            .clone()
    });
    // `ControlBar`: one object's context, or the multi-select context of
    // several.
    let own: Vec<usize> = selected
        .iter()
        .filter_map(|&id| list.find(id))
        .filter(|&i| owner(ctx, &list.objects[i]) == frame.human)
        .collect();
    // The observer's bar has no command contexts (`ControlBar::update`
    // returns after the portrait).
    // A selection the human does not control shows only its portrait.
    let observer_portrait = if observer_bar {
        controlbar::observer_portrait(frame.list, frame.ctx, &selected, &mut loaders.images, fs)
    } else {
        controlbar::uncontrolled_portrait(
            frame.list,
            frame.ctx,
            frame.human,
            &selected,
            &mut loaders.images,
            fs,
        )
    };
    let bar = if observer_bar {
        None
    } else if own.len() > 1 {
        controlbar::build_multi_bar(frame.list, frame.ctx, &own, &mut loaders.images, fs)
    } else {
        first.map(|i| controlbar::build_bar(frame.list, frame.ctx, i, &mut loaders.images, fs))
    };
    let pip_icons = [&b"SCPPipFull"[..], b"SCPPipEmpty"].map(|name| {
        loaders
            .images
            .find_sized(fs, name)
            .map(|(image, size)| icons::Icon { image, size })
    });
    let ammo_icons = [&b"SCPAmmoFull"[..], b"SCPAmmoEmpty"].map(|name| {
        loaders
            .images
            .find_sized(fs, name)
            .map(|(image, size)| icons::Icon { image, size })
    });
    let veterancy_icons = [&b"SCVeter1"[..], b"SCVeter2", b"SCVeter3"].map(|name| {
        loaders
            .images
            .find_sized(fs, name)
            .map(|(image, size)| icons::Icon { image, size })
    });
    let generals = generals::build(
        frame.list,
        frame.ctx,
        frame.human,
        &mut loaders.images,
        fs,
        &loaders.text,
    );
    let home = command_center_view(frame.list, frame.ctx, frame.human);
    let (list, ctx) = (&*frame.list, &*frame.ctx);
    let (waypoints, rallies) = selection_paths(list, ctx, &own);
    let marker = (selected.len() == 1)
        .then(|| rallies.first().and_then(|l| l.points.last().copied()))
        .flatten();
    let marker_colour = ctx.players.players.get(frame.human).map_or([1.0; 3], |p| {
        iron_dunes_viewer::player_rgb(p.color).map(|c| f32::from(c) / 255.0)
    });
    let path_models = path_models(
        &mut loaders.library,
        fs,
        &waypoints,
        &rallies,
        marker.map(|at| (at, marker_colour, ctx.frame)),
    );
    let hero = hero_of(list, ctx, frame.human);
    let drawables = drawable_list(list, ctx, frame.human);
    let team_views = std::array::from_fn(|team| {
        let squad = list.selections.hotkey(frame.human, team)?;
        squad
            .ids()
            .iter()
            .filter_map(|&id| list.find(id))
            .rfind(|&i| iron_dunes_logic::dispatch::selection::is_selectable(list, ctx, i))
            .map(|i| list.objects[i].position)
    });
    // `DozerActionDoActionState::update`: a structure finished by a
    // locally controlled dozer is told (`TheInGameUI->message`).
    let mut built = Vec::new();
    let mut building = HashSet::new();
    let mut constructions_completed = 0;
    let mut owners = HashMap::new();
    let mut powers = HashSet::new();
    for &i in &list.registered {
        let o = &list.objects[i];
        if o.status & OBJECT_STATUS_DESTROYED != 0 {
            continue;
        }
        let who = owner(ctx, o);
        owners.insert(o.id, who);
        if who == frame.human
            && o.modules
                .iter()
                .any(|m| matches!(m.state, ModuleState::SpecialPower(_)))
        {
            powers.insert(o.id);
        }
        if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
            building.insert(o.id);
            continue;
        }
        if loaders.building.contains(&o.id) {
            constructions_completed += 1;
        }
        if loaders.building.contains(&o.id)
            && list
                .find(o.builder)
                .is_some_and(|d| owner(ctx, &list.objects[d]) == frame.human)
        {
            let thing = &ctx.things.templates[o.template];
            let name = loaders
                .text
                .fetch_raw(&thing.display_name)
                .unwrap_or_else(|| {
                    let format = loaders.text.fetch_shown(b"INI:MissingDisplayName");
                    format.replacen("%s", &String::from_utf8_lossy(&thing.name), 1)
                });
            built.push((name, [o.position[0], o.position[1]]));
        }
    }
    loaders.building = building;
    let local = ctx.players.players.get(frame.human);
    let ui_marks = loaders.ui_watch.marks(crate::ui_marks::UiState {
        sciences: ctx
            .players
            .players
            .iter()
            .map(|p| p.sciences.len())
            .collect(),
        owners,
        upgrades: local.map_or((0, 0), |p| (p.upgrades_in_progress, p.upgrades_completed)),
        powers,
        constructions_completed,
    });
    // `VictoryConditions::update` tells a defeat only when it comes after
    // frame 1 (`getFrame() > 1`); this frame's state is the update of the
    // frame before it. A defeat already there when the client first looks
    // (a loaded game) was told before.
    let now_defeated: Vec<usize> = (0..ctx.players.player_count)
        .filter(|&i| ctx.players.is_defeated.get(i).copied().unwrap_or(false))
        .collect();
    let defeated = told_defeats(&mut loaders.defeat_untold, &now_defeated, ctx.frame)
        .into_iter()
        .map(|i| (i, player_name(names, i)))
        .collect();
    let score_screen = if outcome.is_some() || exited {
        let (images, text) = (&mut loaders.images, &loaders.text);
        let replay = loaders.replay_selection.is_some();
        loaders
            .score_screen
            .get_or_insert_with(|| {
                score::ScoreScreen::load(fs, images, text).map(|mut s| {
                    s.replay = replay;
                    Arc::new(s)
                })
            })
            .clone()
    } else {
        None
    };
    let scores = if score_screen.is_some() {
        let only = loaders.campaign.then_some(frame.human);
        score_rows(ctx, names, only, &mut loaders.images, fs)
    } else {
        Vec::new()
    };
    let advice = if score_screen.is_some() {
        let local = loaders.local_player.unwrap_or(frame.human);
        let listed = scores.iter().any(|r| r.player == local);
        loaders
            .advice
            .get_or_insert_with(|| academy_advice(ctx, local, listed, &loaders.text))
            .clone()
    } else {
        Vec::new()
    };
    Snapshot {
        home,
        hero,
        team_views,
        drawables,
        last_radar_event: None,
        radar: Vec::new(),
        // The frame's `ViewShake`s; the caller stamps them with its tick.
        script: loaders
            .scene
            .take_shakes()
            .into_iter()
            .map(|(at, kind)| {
                let at = Some([at[0], at[1]]);
                (0, script_ui::ScriptEvent::Shake { at, kind })
            })
            .collect(),
        script_ticks: Vec::new(),
        camera: None,
        counters: list.scripts.as_ref().map_or(Vec::new(), |s| {
            s.counters
                .iter()
                .map(|c| (c.name.clone(), c.value))
                .collect()
        }),
        rank_points,
        waypoints,
        rallies,
        path_models,
        defeated,
        laser: loaders.scene.laser_spot(),
        generals,
        built,
        ui_marks,
        messages: Vec::new(),
        diplomacy: diplomacy_rows(ctx, names, &loaders.slots, &loaders.text),
        events: Vec::new(),
        hint: Hint::Nothing,
        has_radar,
        radar_forced: observer_bar,
        observer,
        observer_portrait,
        radar_shroud: loaders
            .radar_shroud
            .update(list, frame.human, play_extent(frame.height_map)),
        radar_overlay: {
            // `W3DRadar::draw` rebuilds the overlay once every
            // `OVERLAY_REFRESH_RATE` (6) client frames. The client's frame
            // count runs ahead of the logic's by the frames drawn before
            // the game; one ahead matches the retail shots' stealth
            // twinkle.
            let refresh = (ctx.frame + 1) / 6;
            if loaders
                .radar_overlay
                .as_ref()
                .is_none_or(|(at, _)| *at != refresh)
            {
                let mut blips = Vec::new();
                for l in &mut radar_blips {
                    l.sort_by_key(|(p, id, _)| (*p, *id));
                    blips.extend(l.iter().map(|(_, _, b)| *b));
                }
                let texture = radar::overlay(&blips, play_extent(frame.height_map));
                loaders.radar_overlay = Some((refresh, texture));
            }
            loaders
                .radar_overlay
                .as_ref()
                .map(|(_, t)| t.clone())
                .unwrap_or_else(|| radar::overlay(&[], [1.0; 2]))
        },
        outcome,
        end_screen,
        frame: frame.ctx.frame,
        drawn,
        objects,
        selected,
        computer,
        bar,
        veterancy_icons,
        ammo_icons,
        pip_icons,
        tip: None,
        money,
        power,
        power_bar,
        chrome,
        idle_workers,
        superweapons,
        floating,
        anims: loaders.anims.clone(),
        score_screen,
        exited,
        scores,
        advice,
        placement,
    }
}

/// The kinds `icon_conditions` reads.
pub(crate) struct IconKinds {
    pub(crate) structure: bool,
    pub(crate) vehicle: bool,
    pub(crate) huge_vehicle: bool,
    pub(crate) no_heal_icon: bool,
    pub(crate) own: bool,
}

/// `Drawable::drawHealing` .. `drawDisabled`'s view of the object.
pub(crate) fn icon_conditions(
    o: &Object,
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    kinds: IconKinds,
) -> anim2d::Conditions {
    let bit = |names: &[&str], name: &str| {
        names
            .iter()
            .position(|n| *n == name)
            .map_or(0, |i| 1u32 << i)
    };
    let last_healing = match o.body.map(|m| &o.modules[m].state) {
        Some(ModuleState::ActiveBody(body)) => body.last_healing_timestamp,
        _ => 0,
    };
    let healing = anim2d::healing_shown(
        iron_dunes_logic::body::health(o),
        iron_dunes_logic::body::max_health(o),
        ctx.frame,
        last_healing,
    );
    // `StickyBombUpdate::getTargetObject`, and its `m_dieFrame`.
    let sticky_bomb = o.modules.iter().find_map(|m| match &m.state {
        ModuleState::StickyBomb {
            target, die_frame, ..
        } if list.find(*target).is_some() => Some(*die_frame),
        _ => None,
    });
    let bonus = o.weapon_bonus_condition;
    let enthusiastic = bit(&WEAPON_BONUS_NAMES, "ENTHUSIASTIC");
    let subliminal = bit(&WEAPON_BONUS_NAMES, "SUBLIMINAL");
    // `DISABLED_HACKED`, `_EMP`, `_PARALYZED`, `_UNDERPOWERED` and
    // `_SUBDUED`, as `DisabledType` numbers them.
    let disabled = [1, 2, 4, 6, 10].iter().fold(0u32, |m, i| m | 1 << i);
    anim2d::Conditions {
        structure: kinds.structure,
        vehicle: kinds.vehicle,
        huge_vehicle: kinds.huge_vehicle,
        no_heal_icon: kinds.no_heal_icon || o.status & OBJECT_STATUS_SOLD != 0,
        healing,
        car_bomb: kinds.own && o.weapon_set_flags & bit(&WEAPON_SET_NAMES, "CARBOMB") != 0,
        sticky_bomb,
        enthusiastic: (bonus & enthusiastic != 0).then_some(bonus & subliminal != 0),
        disabled: o.disabled_mask & disabled != 0,
    }
}

/// `findCommandCenterOrMostExpensiveBuilding` over the human's objects:
/// the (last) command center, else the structure that costs the most to
/// build (`calcCostToBuild`), the first of equals.
pub(super) fn command_center_view(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    human: usize,
) -> Option<[f32; 2]> {
    let command_center = kind_bit("COMMANDCENTER");
    let structure = kind_bit("STRUCTURE");
    let (mut found, mut is_cc, mut best, mut at) = (false, false, -1, [0.0; 2]);
    for &index in &list.registered {
        let o = &list.objects[index];
        if o.status & OBJECT_STATUS_DESTROYED != 0 || owner(ctx, o) != human {
            continue;
        }
        let kind = ctx.things.templates[o.template].kind_of;
        if kind & command_center != 0 {
            is_cc = true;
            at = [o.position[0], o.position[1]];
        } else if !is_cc {
            if kind & structure == 0 {
                continue;
            }
            let (template, position) = (o.template, o.position);
            let cost = iron_dunes_logic::client::cost_to_build(ctx, human, template);
            if cost > best {
                best = cost;
                at = [position[0], position[1]];
            }
        }
        found = true;
    }
    found.then_some(at)
}

/// The client's drawable list: one drawable an object, made with it and
/// prepended (`friend_createDrawable`), so newest (highest id) first.
/// Drawables without objects are not modelled.
pub(super) fn drawable_list(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    human: usize,
) -> Vec<input::DrawableRef> {
    let immobile = kind_bit("IMMOBILE");
    let no_select = kind_bit("NO_SELECT");
    let dozer = kind_bit("DOZER");
    let mut out: Vec<input::DrawableRef> = list
        .registered
        .iter()
        .map(|&i| &list.objects[i])
        .filter(|o| o.status & OBJECT_STATUS_DESTROYED == 0)
        .map(|o| {
            let kind = ctx.things.templates[o.template].kind_of;
            input::DrawableRef {
                id: o.id,
                position: o.position,
                own: owner(ctx, o) == human,
                mobile: kind & immobile == 0 && o.disabled_mask == 0,
                contained: o.contained_by.is_some(),
                no_select: kind & no_select != 0,
                dozer: kind & dozer != 0,
            }
        })
        .collect();
    out.sort_unstable_by_key(|d| std::cmp::Reverse(d.id));
    out
}

/// One entry of `InGameUI::m_idleWorkers`.
#[derive(Clone, Copy)]
pub(super) struct IdleWorker {
    pub(super) id: ObjectId,
    /// The dozer, or what contains it (`selectNextIdleWorker`).
    pub(super) select: ObjectId,
    pub(super) position: Vec3,
}

/// `iNeedAHero`: the human's first `KINDOF_HERO`, or what contains it.
pub(super) fn hero_of(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    human: usize,
) -> Option<(ObjectId, Vec3)> {
    let hero = kind_bit("HERO");
    let index = list.registered.iter().copied().find(|&i| {
        let o = &list.objects[i];
        o.status & OBJECT_STATUS_DESTROYED == 0
            && owner(ctx, o) == human
            && ctx.things.templates[o.template].kind_of & hero != 0
    })?;
    let o = &list.objects[index];
    let shown = o.contained_by.unwrap_or(index);
    let s = &list.objects[shown];
    Some((s.id, s.position))
}

/// Hands the window a snapshot with the models and textures it needs.
pub(super) fn publish(shared: &Shared, loaders: &mut Loaders, mut shot: Snapshot) {
    let mut status = lock(&shared.status);
    // A snapshot the window has not taken keeps its click events.
    if let Some(mut old) = status.latest.take() {
        old.events.append(&mut shot.events);
        shot.events = old.events;
        old.script.append(&mut shot.script);
        shot.script = old.script;
        old.script_ticks.append(&mut shot.script_ticks);
        shot.script_ticks = old.script_ticks;
        shot.camera = shot.camera.or(old.camera);
        old.built.append(&mut shot.built);
        shot.built = old.built;
        shot.ui_marks += old.ui_marks;
        old.messages.append(&mut shot.messages);
        shot.messages = old.messages;
        old.radar.append(&mut shot.radar);
        shot.radar = old.radar;
    }
    status
        .new_textures
        .append(&mut loaders.library.new_textures);
    status.new_models.append(&mut loaders.library.new_models);
    status
        .new_hud_textures
        .append(&mut loaders.images.new_textures);
    status.latest = Some(shot);
}
