// Based on EA's InGameUI.cpp, RadiusDecal.cpp and Shadow.h.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The radius cursor: the ground decal under the mouse while a command
//! waits for its target (`InGameUI::setRadiusCursor` and
//! `handleRadiusCursor`).
//! - `InGameUI.ini`'s `<Kind>RadiusCursor` blocks are each a
//!   `RadiusDecalTemplate`, one per `RadiusCursorType`.
//! - A command button's `RadiusCursorType` picks one; its radius comes from
//!   the source object's weapon, guard range or the special power
//!   ([`iron_dunes_logic::client_action::radius_cursor_radius`]); none is
//!   drawn at radius 0 or with no texture.
//! - `RadiusDecalTemplate::createRadiusDecal`: a world-aligned decal
//!   `radius * 2` square, its colour the template's, or the owner's player
//!   colour when that is 0; only the local player sees an
//!   `OnlyVisibleToOwningPlayer` one.
//! - `RadiusDecal::update`: its opacity throbs on the logic frame,
//!   `min + (max - min) * (sin(2 pi (frame % throb) / throb) + 1) / 2`,
//!   truncated to 0-255 (`REAL_TO_INT`); an alpha decal's diffuse is that
//!   over the colour (`Shadow::setOpacity`). The port has no scripted
//!   `getDrawIconUI`, which would hide it.

use crate::context::Pending;
use crate::render3d::{Decal, DecalBlend};
use crate::visuals::{queue_decal, ProjectedDecal};
use iron_dunes_data::command::RADIUS_CURSOR_NAMES;
use iron_dunes_data::radius_decal::{self, RadiusDecalTemplate, SHADOW_ALPHA_DECAL};
use iron_dunes_formats::ini::{Ini, IniErrorKind, LoadType};
use iron_dunes_logic::client_action::radius_cursor_radius;
use iron_dunes_logic::object::{NewObjectContext, ObjectList};
use iron_dunes_map::height_map::WorldHeightMap;

/// `InGameUI`'s field naming each `RadiusCursorType`'s template
/// (`TheInGameUIFieldParseTable`).
const FIELDS: [(&str, &str); 29] = [
    ("AttackDamageAreaRadiusCursor", "ATTACK_DAMAGE_AREA"),
    ("AttackScatterAreaRadiusCursor", "ATTACK_SCATTER_AREA"),
    ("AttackContinueAreaRadiusCursor", "ATTACK_CONTINUE_AREA"),
    ("FriendlySpecialPowerRadiusCursor", "FRIENDLY_SPECIALPOWER"),
    (
        "OffensiveSpecialPowerRadiusCursor",
        "OFFENSIVE_SPECIALPOWER",
    ),
    (
        "SuperweaponScatterAreaRadiusCursor",
        "SUPERWEAPON_SCATTER_AREA",
    ),
    ("GuardAreaRadiusCursor", "GUARD_AREA"),
    ("EmergencyRepairRadiusCursor", "EMERGENCY_REPAIR"),
    ("ParticleCannonRadiusCursor", "PARTICLECANNON"),
    ("A10StrikeRadiusCursor", "A10STRIKE"),
    ("CarpetBombRadiusCursor", "CARPETBOMB"),
    ("DaisyCutterRadiusCursor", "DAISYCUTTER"),
    ("ParadropRadiusCursor", "PARADROP"),
    ("SpySatelliteRadiusCursor", "SPYSATELLITE"),
    ("SpectreGunshipRadiusCursor", "SPECTREGUNSHIP"),
    ("HelixNapalmBombRadiusCursor", "HELIX_NAPALM_BOMB"),
    ("NuclearMissileRadiusCursor", "NUCLEARMISSILE"),
    ("EMPPulseRadiusCursor", "EMPPULSE"),
    ("ArtilleryRadiusCursor", "ARTILLERYBARRAGE"),
    ("FrenzyRadiusCursor", "FRENZY"),
    ("NapalmStrikeRadiusCursor", "NAPALMSTRIKE"),
    ("ClusterMinesRadiusCursor", "CLUSTERMINES"),
    ("ScudStormRadiusCursor", "SCUDSTORM"),
    ("AnthraxBombRadiusCursor", "ANTHRAXBOMB"),
    ("AmbushRadiusCursor", "AMBUSH"),
    ("RadarRadiusCursor", "RADAR"),
    ("SpyDroneRadiusCursor", "SPYDRONE"),
    ("ClearMinesRadiusCursor", "CLEARMINES"),
    ("AmbulanceRadiusCursor", "AMBULANCE"),
];

/// `InGameUI::m_radiusCursors`, indexed by `RadiusCursorType`; a cursor
/// the file leaves out keeps the default (no texture, so never drawn).
pub type Templates = Vec<RadiusDecalTemplate>;

fn cursor_index(field: &[u8]) -> Option<usize> {
    let (_, kind) = FIELDS.iter().find(|(f, _)| f.as_bytes() == field)?;
    RADIUS_CURSOR_NAMES.iter().position(|n| n == kind)
}

/// The radius cursor templates of `InGameUI.ini`'s `InGameUI` block; its
/// other fields are skipped.
pub fn parse(text: &[u8]) -> Result<Templates, String> {
    let mut templates = vec![RadiusDecalTemplate::default(); RADIUS_CURSOR_NAMES.len()];
    let mut ini = Ini::new(text, LoadType::Overwrite, None);
    ini.parse_blocks(|block, ini| {
        if block != b"InGameUI" {
            return Err(ini.error(IniErrorKind::UnknownToken, "not an InGameUI block"));
        }
        ini.init_from_ini_any(&mut templates, |ini, templates, field| {
            match cursor_index(field) {
                Some(i) => radius_decal::parse(ini, &mut templates[i]),
                None => Ok(()),
            }
        })
    })
    .map_err(|e| format!("{e:?}"))?;
    Ok(templates)
}

/// `Data\INI\InGameUI.ini`'s templates; none (every cursor empty) when
/// the file is missing or does not parse.
pub fn load(fs: &mut iron_dunes_formats::vfs::FileSystem) -> Templates {
    let mut text = Vec::new();
    let parsed = match fs.copy(b"Data\\INI\\InGameUI.ini", &mut text) {
        Ok(Some(_)) => parse(&text),
        _ => Err("no Data\\INI\\InGameUI.ini".to_owned()),
    };
    parsed.unwrap_or_else(|e| {
        eprintln!("radius cursors: {e}");
        vec![RadiusDecalTemplate::default(); RADIUS_CURSOR_NAMES.len()]
    })
}

/// `RadiusDecal::update`'s opacity, 0-255, at logic frame `frame`.
pub fn opacity(template: &RadiusDecalTemplate, frame: u32) -> u32 {
    let throb = template.opacity_throb_time.max(1);
    let theta = (2.0 * std::f32::consts::PI) * (frame % throb) as f32 / throb as f32;
    let percent = 0.5 * (theta.sin() + 1.0);
    let o =
        (template.min_opacity + percent * (template.max_opacity - template.min_opacity)) * 255.0;
    o.trunc().clamp(0.0, 255.0) as u32
}

/// `Shadow::setColor` then `setOpacity` on an alpha decal: the colour's
/// low 24 bits under the opacity, as an RGBA vertex colour.
pub fn diffuse(colour: u32, opacity: u32) -> [f32; 4] {
    let c = colour & 0x00ff_ffff;
    [
        ((c >> 16) & 0xff) as f32 / 255.0,
        ((c >> 8) & 0xff) as f32 / 255.0,
        (c & 0xff) as f32 / 255.0,
        opacity.min(255) as f32 / 255.0,
    ]
}

/// One drawn radius cursor.
pub struct Cursor<'a> {
    pub template: &'a RadiusDecalTemplate,
    pub radius: f32,
    /// The world point under the mouse (or the radar's).
    pub position: [f32; 2],
    /// The source object's controlling player's colour.
    pub owner_colour: u32,
    /// The owner is the local player.
    pub local_owner: bool,
    pub frame: u32,
}

/// `createRadiusDecal`, placed and updated: the decal, if any.
pub fn decal(cursor: &Cursor<'_>, map: &WorldHeightMap, texture: Option<u32>) -> Option<Decal> {
    let t = cursor.template;
    if t.name.is_empty() || cursor.radius <= 0.0 {
        return None;
    }
    if t.only_visible_to_owning_player && !cursor.local_owner {
        return None;
    }
    texture?;
    let size = cursor.radius * 2.0;
    let mut decal = queue_decal(
        map,
        &ProjectedDecal {
            position: cursor.position,
            axes: None,
            size: [size, size],
            oow_size: [1.0 / size, 1.0 / size],
            offset: [0.0, 0.0],
            layer_height: 0.0,
        },
        texture,
        if t.shadow_type & SHADOW_ALPHA_DECAL != 0 {
            DecalBlend::Alpha
        } else {
            DecalBlend::Additive
        },
    )?;
    let colour = if t.color == 0 {
        cursor.owner_colour
    } else {
        t.color
    };
    let opacity = opacity(t, cursor.frame);
    let diffuse = if t.shadow_type & SHADOW_ALPHA_DECAL != 0 {
        diffuse(colour, opacity)
    } else {
        // `SHADOW_ADDITIVE_DECAL`: the colour scaled by the opacity.
        let [r, g, b, _] = diffuse(colour, 255);
        let k = opacity as f32 / 255.0;
        [r * k, g * k, b * k, 1.0]
    };
    for v in &mut decal.vertices {
        v.colour = diffuse;
    }
    Some(decal)
}

/// The radius cursor of `pending`'s button at `position`, sized from its
/// source object (the bar's object, or a shortcut's most ready one) as
/// `setRadiusCursor` does; `texture` loads a cursor's `<Texture>.tga`.
/// Retail sizes it once as the cursor type changes; this sizes it each
/// frame it is drawn.
#[allow(clippy::too_many_arguments)]
pub fn for_pending(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    local_player: usize,
    map: &WorldHeightMap,
    templates: &Templates,
    pending: Pending,
    position: [f32; 2],
    texture: impl FnOnce(usize, &[u8]) -> Option<u32>,
) -> Option<Decal> {
    let button = ctx.commands.buttons.get(pending.button)?;
    let template = templates.get(button.radius_cursor)?;
    if button.radius_cursor == 0 || template.name.is_empty() {
        return None;
    }
    let object = list.find(pending.source)?;
    let player = iron_dunes_logic::client::controlling_player(list, ctx, object);
    let power = button
        .special_power
        .as_deref()
        .and_then(|name| ctx.special_powers.find(name));
    let radius = radius_cursor_radius(
        list,
        ctx,
        object,
        button.radius_cursor,
        button.weapon_slot,
        power,
    );
    if radius <= 0.0 {
        return None;
    }
    let mut name = template.name.clone();
    name.extend_from_slice(b".tga");
    let texture = texture(button.radius_cursor, &name);
    decal(
        &Cursor {
            template,
            radius,
            position,
            owner_colour: ctx.players.players.get(player)?.color,
            local_owner: player == local_player,
            frame: ctx.frame,
        },
        map,
        texture,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const INI: &[u8] = b"InGameUI\r\n  MaxSelectionSize = 0\r\n  GuardAreaRadiusCursor\r\n    Texture = SCCGuard_Generic\r\n    Style = SHADOW_ALPHA_DECAL\r\n    OpacityMin = 50%\r\n    OpacityMax = 100%\r\n    OpacityThrobTime = 1000\r\n    Color = R:240 G:240 B:240\r\n    OnlyVisibleToOwningPlayer = Yes\r\n  End\r\n  SpectreGunshipRadiusCursor\r\n    Texture = SCCSpecTarg\r\n    OpacityMin = 55%\r\n    OpacityMax = 75%\r\n    OpacityThrobTime = 500\r\n  End\r\nEnd\r\n";

    #[test]
    fn parses_the_cursor_blocks_by_type() {
        let t = parse(INI).expect("parsed");
        let guard = &t[RADIUS_CURSOR_NAMES
            .iter()
            .position(|n| *n == "GUARD_AREA")
            .unwrap()];
        assert_eq!(guard.name, b"SCCGuard_Generic");
        assert_eq!(guard.min_opacity, 0.5);
        // 1000 ms at 30 frames a second.
        assert_eq!(guard.opacity_throb_time, 30);
        assert_eq!(guard.color & 0x00ff_ffff, 0x00f0_f0f0);
        let spectre = &t[RADIUS_CURSOR_NAMES
            .iter()
            .position(|n| *n == "SPECTREGUNSHIP")
            .unwrap()];
        assert_eq!(spectre.name, b"SCCSpecTarg");
        assert_eq!(spectre.opacity_throb_time, 15);
        // Unnamed cursors stay empty.
        assert!(t[0].name.is_empty());
    }

    #[test]
    fn opacity_throbs_between_min_and_max() {
        let t = RadiusDecalTemplate {
            min_opacity: 0.5,
            max_opacity: 1.0,
            opacity_throb_time: 30,
            ..Default::default()
        };
        // sin 0 = 0: halfway, 0.75 * 255 = 191.25.
        assert_eq!(opacity(&t, 0), 191);
        assert_eq!(opacity(&t, 30), 191);
        // A quarter turn: the maximum.
        assert_eq!(opacity(&t, 7), 254);
        assert!(opacity(&t, 22) <= 128);
        assert_eq!(
            diffuse(0xff11_2233, 128),
            [
                0x11 as f32 / 255.0,
                0x22 as f32 / 255.0,
                0x33 as f32 / 255.0,
                128.0 / 255.0
            ]
        );
    }

    #[test]
    fn an_owner_only_cursor_hides_from_others() {
        let t = RadiusDecalTemplate {
            name: b"x".to_vec(),
            ..Default::default()
        };
        let map = WorldHeightMap::default();
        let c = Cursor {
            template: &t,
            radius: 50.0,
            position: [0.0, 0.0],
            owner_colour: 0,
            local_owner: false,
            frame: 0,
        };
        assert!(decal(&c, &map, Some(1)).is_none());
    }

    #[test]
    fn the_decal_is_centred_and_tinted_by_the_owner() {
        let t = RadiusDecalTemplate {
            name: b"x".to_vec(),
            min_opacity: 1.0,
            max_opacity: 1.0,
            ..Default::default()
        };
        let map = WorldHeightMap {
            width: 40,
            height: 40,
            border_size: 0,
            data: vec![16; 1600],
            ..WorldHeightMap::default()
        };
        let c = Cursor {
            template: &t,
            radius: 50.0,
            position: [200.0, 200.0],
            owner_colour: 0xff00_ff00,
            local_owner: true,
            frame: 3,
        };
        let d = decal(&c, &map, Some(7)).expect("a decal");
        assert_eq!(d.texture, Some(7));
        assert_eq!(d.blend, DecalBlend::Alpha);
        // A projected decal: its texture's top level alone.
        assert!(d.top_mip);
        // The cells the 100-unit square touches, two triangles each.
        assert!(!d.vertices.is_empty());
        for v in &d.vertices {
            assert_eq!(v.colour, [0.0, 1.0, 0.0, 1.0]);
            // uv 0.5 at the centre, 1 / (2 r) per unit away.
            let expect_u = (v.pos[0] - 200.0) / 100.0 + 0.5;
            assert!((v.uv[0] - expect_u).abs() < 1e-5);
            assert!(v.pos[0] >= 140.0 && v.pos[0] <= 260.0);
        }
        // Radius 0: nothing.
        assert!(decal(&Cursor { radius: 0.0, ..c }, &map, Some(7)).is_none());
    }
}
