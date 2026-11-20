//! What each drawn object becomes in a frame, for both `watch3d` and `play`:
//! its posed models, house colour and lights, riders, icons, the player's
//! shroud, and the frame's decals, shadows and streaks
//! ([`frame_extras`]).

use super::*;

/// What [`frame_extras`] adds to a frame: decals, shadow volumes, streaks
/// and the object that draws each streak (none for a tracer).
pub(super) type FrameExtras = (
    Vec<Decal>,
    Vec<[f32; 3]>,
    Vec<Streak>,
    Vec<Option<ObjectId>>,
);

/// What a frame draws besides its objects, as `PlayScene::draw` and the
/// replay's worker both lay it: the scorches and tracks, each drawn
/// model's shadow (`models` and their `owners`, posed in `palette`), and
/// the weapons' bands.
#[allow(clippy::too_many_arguments)]
pub(super) fn frame_extras(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    library: &ModelLibrary,
    effects: &Effects,
    textures: &VisualTextures,
    models: &[ModelInstance],
    owners: &[usize],
    palette: &[Rows],
) -> FrameExtras {
    let (shadows, casters) = crate::visuals::shadows(list, ctx, models, owners, textures, library);
    let casters = crate::shadow::volumes(ctx, &casters, library, palette);
    // The terrain's scorches and tracks, then the decal shadows.
    let mut decals = Vec::new();
    if let Some(terrain) = ctx.terrain {
        let shade = crate::decals::terrain_shade(terrain.height_map);
        decals.extend(crate::decals::scorch_decal(
            &effects.scorches,
            terrain.height_map,
            crate::decals::scorch_shade(terrain.height_map),
            effects.scorch_texture.flatten(),
        ));
        for track in effects.tracks.values().chain(&effects.fading_tracks) {
            decals.extend(track.decal(shade));
        }
    }
    decals.extend(shadows);
    // The streaks, and the object that draws each (tracers have none).
    let mut streaks = Vec::new();
    crate::visuals::tracer_streaks(&effects.tracers, &mut streaks);
    let mut streak_owners = vec![None; streaks.len()];
    crate::visuals::stream_streaks(
        list,
        ctx,
        textures,
        ctx.frame,
        &mut streaks,
        &mut streak_owners,
    );
    crate::visuals::laser_streaks(
        effects.all_lasers(),
        ctx,
        ctx.frame,
        &mut streaks,
        &mut streak_owners,
    );
    (decals, casters, streaks, streak_owners)
}

/// Drops the streaks whose drawing object is not `shown` (tracers, which
/// have no object, stay).
pub(super) fn hide_streaks(
    streaks: &mut Vec<crate::render3d::Streak>,
    owners: &mut Vec<Option<ObjectId>>,
    shown: impl Fn(ObjectId) -> bool,
) {
    let mut keep = owners.iter().map(|o| o.is_none_or(&shown));
    streaks.retain(|_| keep.next().unwrap_or(true));
    owners.retain(|o| o.is_none_or(&shown));
}

/// The first human player, else player 1.
pub(super) fn default_player(ctx: &NewObjectContext<'_>) -> usize {
    ctx.players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .unwrap_or(1)
}

/// The player of a replay's slot (`player<n>`).
pub(super) fn slot_player(ctx: &NewObjectContext<'_>, slot: i32) -> Option<usize> {
    let name = format!("player{slot}");
    ctx.players
        .players
        .iter()
        .position(|p| ctx.name_keys.key_to_name(p.name_key) == Some(name.as_bytes()))
}

/// `drawablePostDraw`'s `drawIconUI` over each drawable it reaches: shown
/// (not inside a container, and its shroud status for the local `player`
/// no worse than partly clear), alive and not `KINDOF_IGNORED_IN_GUI`
/// (the icons below `drawConstructPercent`). `local` is the replay's
/// local slot, whose car bombs show.
pub(super) fn icon_marks(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: Option<usize>,
    local: Option<usize>,
    out: &mut Vec<IconMark>,
) {
    let (ignored, mob_nexus) = (kind_bit("IGNORED_IN_GUI"), kind_bit("MOB_NEXUS"));
    let (structure, vehicle) = (kind_bit("STRUCTURE"), kind_bit("VEHICLE"));
    let (huge_vehicle, no_heal_icon) = (kind_bit("HUGE_VEHICLE"), kind_bit("NO_HEAL_ICON"));
    for &index in &list.registered {
        let o = &list.objects[index];
        if o.status & OBJECT_STATUS_DESTROYED != 0
            || o.contained_by.is_some()
            || o.effectively_dead
            || player.is_some_and(|p| !crate::radar::object_visible(list, index, p, false))
        {
            continue;
        }
        let kind = ctx.things.templates[o.template].kind_of;
        let g = &o.geometry;
        let Some(box_width) =
            crate::icons::health_box_width(g.major_radius, g.minor_radius, kind & ignored != 0)
        else {
            continue;
        };
        let top = oxide_hour_logic::collide::max_height_above_position(g);
        let p = o.position;
        let owner = ctx
            .teams
            .teams
            .get(o.team)
            .map(|t| ctx.teams.prototypes[t.prototype].owner);
        out.push(IconMark {
            id: o.id,
            at: [
                p[0],
                p[1],
                p[2] + crate::icons::health_box_lift(top, kind & mob_nexus != 0),
            ],
            box_width,
            veterancy: o.veterancy_level,
            conditions: crate::play::icon_conditions(
                o,
                list,
                ctx,
                crate::play::IconKinds {
                    structure: kind & structure != 0,
                    vehicle: kind & vehicle != 0,
                    huge_vehicle: kind & huge_vehicle != 0,
                    no_heal_icon: kind & no_heal_icon != 0,
                    own: owner.is_some() && owner == local,
                },
            ),
        });
    }
}

/// The player's shroud over the partition cells (`W3DDisplay::setShroudLevel`).
pub(super) fn player_shroud(list: &ObjectList, player: usize, levels: [u8; 3], out: &mut Shroud) {
    let p = &list.partition;
    out.width = p.cell_count[0].max(0) as u32;
    out.height = p.cell_count[1].max(0) as u32;
    out.cell_size = p.cell_size;
    out.levels.clear();
    out.levels.extend(p.cells.iter().map(|c| {
        if player >= c.shroud.len() {
            return levels[0];
        }
        match c.shroud_status(player) {
            CellShroudStatus::Clear => levels[0],
            CellShroudStatus::Fogged => levels[1],
            CellShroudStatus::Shrouded => levels[2],
        }
    }));
}

/// `OXIDE_HOUR_DRAWN_DUMP=FRAME` or `FIRST-LAST`: the logic frames whose
/// drawn objects are listed on stderr ("Drawn F id template x y z models
/// N opacity O angle A turrets T0 T1 rotation R condition C [module model
/// frame]...").
pub(super) fn drawn_dump(frame: u32) -> bool {
    static RANGE: std::sync::OnceLock<Option<(u32, u32)>> = std::sync::OnceLock::new();
    RANGE
        .get_or_init(|| {
            let v = oxide_hour_core::env::var("OXIDE_HOUR_DRAWN_DUMP").ok()?;
            let (a, b) = v.split_once('-').unwrap_or((&v, &v));
            Some((a.parse().ok()?, b.parse().ok()?))
        })
        .is_some_and(|(a, b)| (a..=b).contains(&frame))
}

pub(super) fn kind_bit(name: &str) -> u128 {
    1 << KIND_OF_NAMES
        .iter()
        .position(|kind| *kind == name)
        .expect("a KindOf name")
}

/// The map's object lights (`TerrainObjectsLighting` at its time of day),
/// as `W3DScene` sets them: towards each light, its diffuse, and the first
/// light's ambient; and `InfantryLight<time>Scale` at that time of day,
/// which `updateFixedLightEnvironments` scales infantry's lights by.
pub(super) fn object_lights(map: &WorldHeightMap, infantry_light_scale: &[f32; 5]) -> ObjectLights {
    let Some(lighting) = &map.lighting else {
        return ObjectLights::default();
    };
    let time = usize::try_from(lighting.time_of_day - 1)
        .unwrap_or(1)
        .min(3);
    let lights = &lighting.terrain_objects_lighting[time];
    let toward = |p: [f32; 3]| {
        let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
        if l > 0.0 {
            p.map(|c| -c / l)
        } else {
            [0.0, 0.0, 1.0]
        }
    };
    // `W3DShadowManager::setShadowColor`, else its `0x7fa0a0a0`.
    let shadow = lighting.shadow_color.unwrap_or(0x7fa0_a0a0);
    ObjectLights {
        ambient: lights[0].ambient,
        lights: [0, 1, 2].map(|i| (toward(lights[i].light_pos), lights[i].diffuse)),
        shadow: [16, 8, 0].map(|b| ((shadow >> b) & 0xff) as f32 / 255.0),
        infantry_scale: infantry_light_scale[time + 1],
    }
}

/// Runs one logic frame of every drawn object's animation.
pub(crate) fn animate_frame(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    fs: &mut FileSystem,
    library: &mut ModelLibrary,
    animator: &mut Animator,
) {
    for &index in &list.registered {
        let object = &list.objects[index];
        if object.status & OBJECT_STATUS_DESTROYED != 0 {
            continue;
        }
        if object.contained_by.is_some() && !drawn_rider(list, ctx, index) {
            animator.keep(object.id);
            continue;
        }
        let mut condition = (model_condition(list, ctx, index).unwrap_or(object.module_conditions)
            & !crate::animate::dead_cleared_conditions(list, index))
            | crate::animate::death_conditions(list, index)
            | crate::animate::power_plant_conditions(list, index)
            | crate::animate::radar_conditions(list, index)
            | crate::animate::jet_conditions(list, index)
            | crate::animate::supply_conditions(list, ctx, index);
        // A collapse that has ended swaps the drawable's `RUBBLE` for
        // `POST_COLLAPSE`.
        if crate::effects::collapse_states(ctx, object)
            .iter()
            .any(|c| c.state == oxide_hour_logic::death::StructureCollapseState::Done)
        {
            condition = (condition & !condition_bit("RUBBLE")) | condition_bit("POST_COLLAPSE");
        }
        animator.update_object(list, ctx, fs, library, index, condition);
    }
    animator.end_frame();
}

/// The posed models of the drawable of `object` into `models` and
/// `palette`; false when it has no drawable state yet (a box or flare stands in).
#[allow(clippy::too_many_arguments)]
pub(super) fn object_models(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    library: &ModelLibrary,
    animator: &Animator,
    effects: &Effects,
    index: usize,
    colour: [f32; 3],
    models: &mut Vec<ModelInstance>,
    palette: &mut Vec<Rows>,
    captures: &mut Vec<(usize, Rows)>,
    rider: Option<&RiderDraw>,
) -> bool {
    let object = &list.objects[index];
    let Some(anim) = animator.object(object.id) else {
        return false;
    };
    let drawn = crate::animate::drawn_template(list, index);
    let angles = turret_angles(list, index);
    for (module, m) in anim.modules.iter().enumerate() {
        // `W3DScienceModelDraw::doDrawModule`: hidden from an active local
        // player without the science (an observer sees it).
        if let (Some(science), Some(p)) = (
            library.required_science(drawn, module),
            effects
                .local_player
                .and_then(|p| ctx.players.players.get(p)),
        ) {
            if !p.has_science(science) && !p.observer && !p.is_player_dead {
                continue;
            }
        }
        // A model that does not load leaves its draw module without a
        // render object, which draws nothing (`W3DModelDraw::setModelState`
        // after `Create_Render_Obj` returns null).
        let Shown::Model(model) = m.shown else {
            continue;
        };
        let Some(state) = m.state else { continue };
        // `W3DDependencyModelDraw::doDrawModule`: drawn only once its
        // container's draw clears it, and then (`adjustTransformMtx`) at
        // the container's bone when it names one.
        let mut attached = None;
        if library.dependency_bone(drawn, module).is_some() {
            match rider {
                Some(r) if r.cleared => {
                    attached = r.roots.iter().find(|(m, _)| *m == module).map(|(_, r)| *r);
                }
                _ => continue,
            }
        }
        let info = library.state_info(drawn, module, state);
        let mut rows =
            attached.unwrap_or_else(|| model_root(list, ctx, library, index, module, state));
        // A collapsing structure's instance matrix.
        if let Some(off) = effects.collapse_offsets.get(&object.id) {
            let r = crate::effects::object_rows(list, index);
            for (row, o) in rows.iter_mut().zip(&r) {
                row[3] += o[0] * off[0] + o[1] * off[1] + o[2] * off[2];
            }
        }
        captures.clear();
        if let Some(info) = info {
            turret_captures(
                info,
                library.skeleton(model),
                ctx.name_keys,
                angles,
                captures,
            );
        }
        let bone_base = palette.len() as u32;
        let played = m.play.map(|play| (library.anim(play.anim), play.frame));
        library
            .skeleton(model)
            .pose(&rows, played, captures, palette);
        if let Some((anim, frame)) = played {
            crate::models::collapse_hidden_bones(
                anim,
                frame,
                captures,
                &mut palette[bone_base as usize..],
            );
        }
        crate::visuals::collapse_muzzles(
            palette,
            bone_base as usize,
            library,
            model,
            info,
            library.module_data(drawn, module),
            object,
            ctx,
        );
        models.push(ModelInstance {
            model,
            bone_base,
            house: colour,
            opacity: 1.0,
            heat: 0.0,
            heat_only: false,
            tint: [0.0; 3],
            infantry: ctx.things.templates[object.template].kind_of & kind_bit("INFANTRY") != 0,
            // A tank draw's treads keep offset 0 until it is first drawn.
            treads: effects.tread_offsets(object.id, module, model).or_else(|| {
                library
                    .tread_draw(drawn, module)
                    .filter(|(t, _)| t.animation_rate != 0.0)
                    .map(|_| [0.0; 3])
            }),
        });
    }
    true
}

/// How a rider its container shows is drawn: whether the container's
/// draw clears its dependency draws, and where those attached to a bone
/// of the container sit.
pub(crate) struct RiderDraw {
    /// The container has an Overlord draw (`W3DOverlordTankDraw`,
    /// `W3DOverlordTruckDraw`, `W3DOverlordAircraftDraw`), which draws
    /// its rider and clears its dependency (`doDrawModule`'s
    /// `notifyDrawableDependencyCleared`).
    pub cleared: bool,
    /// Each attached dependency draw's root: the container drawable's
    /// bone (`getCurrentWorldspaceClientBonePositions`), else its
    /// transform.
    pub roots: Vec<(usize, Rows)>,
}

/// Whether `index` is a contained object its container shows rather than
/// encloses (`isEnclosingContainerFor` false: an Overlord's portable
/// structure, a Helix's, a Sentinel's upper cannon). Its drawable stays
/// in the world (`OpenContain::onContaining` removes only enclosed ones).
pub(crate) fn drawn_rider(list: &ObjectList, ctx: &NewObjectContext<'_>, index: usize) -> bool {
    list.objects[index].contained_by.is_some()
        && !oxide_hour_logic::contain::is_enclosed_rider(list, ctx, index)
}

/// The draw of rider `index` of `container`, whose models this frame are
/// `container_models` (bones in `palette`).
pub(super) fn rider_draw(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    library: &ModelLibrary,
    index: usize,
    container: usize,
    container_models: &[ModelInstance],
    palette: &[Rows],
) -> RiderDraw {
    let things = ctx.things;
    let overlord = things.templates[list.objects[container].template]
        .draw_modules
        .iter()
        .any(|n| {
            matches!(
                n.name.as_slice(),
                b"W3DOverlordTankDraw" | b"W3DOverlordTruckDraw" | b"W3DOverlordAircraftDraw"
            )
        });
    let mut roots = Vec::new();
    if overlord {
        let drawn = crate::animate::drawn_template(list, index);
        let count = things.templates[drawn].draw_modules.len();
        for module in 0..count {
            let Some(bone) = library.dependency_bone(drawn, module) else {
                continue;
            };
            if bone.is_empty() {
                continue;
            }
            let at = container_models
                .iter()
                .find_map(|m| {
                    library
                        .skeleton(m.model)
                        .bone(bone)
                        .map(|b| palette[m.bone_base as usize + b])
                })
                .unwrap_or_else(|| crate::effects::object_rows(list, container));
            roots.push((module, at));
        }
    }
    RiderDraw {
        cleared: overlord,
        roots,
    }
}

/// The house colour of the object's owner.
pub(crate) fn house_colour(
    ctx: &NewObjectContext<'_>,
    object: &oxide_hour_logic::object::Object,
) -> [f32; 3] {
    let team = &ctx.teams.teams[object.team];
    let owner = ctx.teams.prototypes[team.prototype].owner;
    let rgb = ctx
        .players
        .players
        .get(owner)
        .map_or([150, 150, 150], |p| player_rgb(p.color));
    rgb.map(|c| f32::from(c) / 255.0)
}

/// The house colour a disguised object's drawable shows `viewer`
/// (`StealthUpdate::changeVisualDisguise`): to an active viewer whose
/// default team its controller is not allied with, the disguise's
/// player's colour; otherwise, and with no viewer, its own
/// ([`house_colour`]).
pub(crate) fn drawn_house_colour(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
    viewer: Option<usize>,
) -> [f32; 3] {
    use oxide_hour_logic::module::ModuleState;
    use oxide_hour_logic::player::Relationship;
    let object = &list.objects[index];
    let own = house_colour(ctx, object);
    let disguise = object.modules.iter().find_map(|m| match m.state {
        ModuleState::Stealth {
            drawable_template: Some(_),
            disguise_as_player_index,
            ..
        } => Some(disguise_as_player_index),
        _ => None,
    });
    let (Some(disguise), Some(client)) =
        (disguise, viewer.and_then(|v| ctx.players.players.get(v)))
    else {
        return own;
    };
    let team = &ctx.teams.teams[object.team];
    let controller = ctx.teams.prototypes[team.prototype].owner;
    let allied = client.default_team.is_some_and(|t| {
        ctx.players
            .players
            .get(controller)
            .is_some_and(|p| p.get_relationship(ctx.teams, t) == Relationship::Allies)
    });
    // `isPlayerActive`.
    let active = !client.observer && !client.is_player_dead;
    match usize::try_from(disguise)
        .ok()
        .and_then(|d| ctx.players.players.get(d))
    {
        Some(p) if !allied && active => player_rgb(p.color).map(|c| f32::from(c) / 255.0),
        _ => own,
    }
}

/// Every drawn object into `out`: its models where they load, a small
/// billboard for a projectile without one, else its box. Each model's
/// posed bones go to the palette.
#[allow(clippy::too_many_arguments)]
pub(super) fn drawables(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    library: &ModelLibrary,
    animator: &Animator,
    effects: &Effects,
    flare: Option<u32>,
    fog: Option<&crate::fog::Fog>,
    looks: &crate::stealth_look::StealthLooks,
    out_frame: &mut DrawnFrame,
) {
    let DrawnFrame {
        boxes: out,
        models,
        palette,
        owners,
        sprites,
        ribbons,
        ..
    } = out_frame;
    out.clear();
    models.clear();
    owners.clear();
    palette.clear();
    sprites.clear();
    ribbons.clear();
    let structure = kind_bit("STRUCTURE");
    let projectile = kind_bit("PROJECTILE");
    let shrub = kind_bit("SHRUBBERY") | kind_bit("OPTIMIZED_TREE");
    let box_geometry = GEOMETRY_NAMES.iter().position(|n| *n == "BOX");
    let sphere_geometry = GEOMETRY_NAMES.iter().position(|n| *n == "SPHERE");
    let mut captures = Vec::new();
    // The riders a container shows rather than encloses (an Overlord's
    // or Helix's turret, a Sentinel's upper cannon) draw after their
    // containers, whose drawn bones they may sit on.
    let riders: Vec<usize> = list
        .registered
        .iter()
        .copied()
        .filter(|&i| {
            let o = &list.objects[i];
            o.status & OBJECT_STATUS_DESTROYED == 0
                && o.contained_by.is_some()
                && drawn_rider(list, ctx, i)
        })
        .collect();
    let mut drawn_models: std::collections::HashMap<usize, (usize, usize)> =
        std::collections::HashMap::new();
    let order =
        (list.registered.iter().map(|&i| (i, false))).chain(riders.iter().map(|&i| (i, true)));
    for (index, second) in order {
        let object = &list.objects[index];
        if object.status & OBJECT_STATUS_DESTROYED != 0 {
            continue;
        }
        let rider = match object.contained_by {
            None => None,
            Some(container) => {
                if !second {
                    continue;
                }
                // Shown with its container, or not at all.
                let Some(&(from, to)) = drawn_models.get(&container) else {
                    continue;
                };
                Some(rider_draw(
                    list,
                    ctx,
                    library,
                    index,
                    container,
                    &models[from..to],
                    palette,
                ))
            }
        };
        if rider.is_none() && fog.is_some_and(|f| !f.shown(object.id)) {
            continue;
        }
        let template = &ctx.things.templates[object.template];
        let kind = template.kind_of;
        let g = &object.geometry;
        let (hx, hy) = if Some(g.geometry_type) == box_geometry {
            (g.major_radius, g.minor_radius)
        } else {
            (g.major_radius, g.major_radius)
        };
        let height = if Some(g.geometry_type) == sphere_geometry {
            2.0 * g.major_radius
        } else {
            g.height
        };
        let mut colour = drawn_house_colour(list, ctx, index, effects.local_player);
        let first = models.len();
        if object_models(
            list,
            ctx,
            library,
            animator,
            effects,
            index,
            colour,
            models,
            palette,
            &mut captures,
            rider.as_ref(),
        ) {
            drawn_models.insert(index, (first, models.len()));
            let opacity = looks.opacity(object.id);
            let (heat, heat_only) = looks.heat(object.id);
            for m in &mut models[first..] {
                m.opacity = opacity;
                m.heat = heat;
                m.heat_only = heat_only;
            }
            if drawn_dump(ctx.frame) {
                let p = object.position;
                let turrets = crate::animate::turret_angles(list, index);
                let mut states = String::new();
                if let Some(anim) = animator.object(object.id) {
                    for (module, m) in anim.modules.iter().enumerate() {
                        let model = m
                            .state
                            .and_then(|s| {
                                library.state_info(
                                    crate::animate::drawn_template(list, index),
                                    module,
                                    s,
                                )
                            })
                            .map(|i| String::from_utf8_lossy(&i.model_name).into_owned());
                        let frame = m.play.map(|p| (p.frame, p.frames));
                        states.push_str(&format!(" [{module} {model:?} {frame:?}]"));
                    }
                }
                eprintln!(
                    "Drawn {} {} {} {:.1} {:.1} {:.1} models {} opacity {} angle {:.3} \
                     turrets {:.3} {:.3} rotation {} condition {:x}{}",
                    ctx.frame,
                    object.id,
                    String::from_utf8_lossy(&template.name),
                    p[0],
                    p[1],
                    p[2],
                    models.len() - first,
                    opacity,
                    object.orientation,
                    turrets[0].0,
                    turrets[1].0,
                    object.rotation.is_some(),
                    animator
                        .object(object.id)
                        .and_then(|a| a.condition())
                        .unwrap_or(0),
                    states
                );
            }
            owners.resize(models.len(), index);
            continue;
        }
        if rider.is_some() {
            continue;
        }
        if kind & projectile != 0 {
            // A projectile whose draw states run particle systems shows
            // those; any other gets a small flare.
            if !effects.has_state_systems(object.id) {
                sprites.push(Sprite {
                    pos: object.position,
                    size: 5.0,
                    colour: [1.0, 0.85, 0.55, 1.0],
                    angle: 0.0,
                    ground_aligned: false,
                    texture: flare,
                    shader: ParticleShader::Additive,
                    uv: crate::particles::WHOLE_TEXTURE,
                });
            }
            continue;
        }
        let (half, z) = if kind & shrub != 0 {
            colour = [0.2, 0.32, 0.16];
            (
                [
                    hx.clamp(1.0, 6.0),
                    hy.clamp(1.0, 6.0),
                    height.clamp(4.0, 30.0) / 2.0,
                ],
                object.position[2],
            )
        } else {
            let min = if kind & structure != 0 { 2.0 } else { 1.5 };
            (
                [hx.max(min), hy.max(min), (height / 2.0).max(1.0)],
                object.position[2],
            )
        };
        out.push(BoxInstance {
            center: [object.position[0], object.position[1], z],
            half,
            angle: object.orientation,
            colour,
        });
    }
    effects.particles.sprites(sprites);
    effects.particles.ribbons(ribbons);
    effects.w3d.sprites(library, sprites);
}

pub(crate) fn play_lights(map: &WorldHeightMap, fs: &mut FileSystem) -> ObjectLights {
    object_lights(map, &camera_defaults(fs).1.infantry_light_scale)
}
