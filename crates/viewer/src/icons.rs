//! The icons `Drawable::drawIconUI` draws over the world: the health bar
//! (`drawHealthBar` in the region `computeHealthRegion` finds), the
//! construction percent (`drawConstructPercent`) and the veterancy
//! chevrons (`drawVeterancy`). Positions are integer screen pixels as
//! retail's `ICoord2D`/`IRegion2D`, sized for the tactical view's zoom.

use crate::hud::{HudFrame, ImageRef};

/// `BodyDamageType`'s `BODY_DAMAGED` and `BODY_REALLYDAMAGED`, which set
/// `MODELCONDITION_DAMAGED` and `MODELCONDITION_REALLY_DAMAGED`.
pub const BODY_DAMAGED: u8 = 1;
pub const BODY_REALLYDAMAGED: u8 = 2;

/// `Object::getHealthBoxDimensions` (without `CALC_HEALTHBAR_FROM_HITPOINTS`):
/// the box's width from the geometry's major and minor radii, `None` for
/// `KINDOF_IGNORED_IN_GUI`. The height is always 3.
pub fn health_box_width(major_radius: f32, minor_radius: f32, ignored_in_gui: bool) -> Option<f32> {
    if ignored_in_gui {
        return None;
    }
    let size = 20.0f32.max(150.0f32.min(major_radius + minor_radius));
    Some(20.0f32.max(size * 2.0))
}

/// `Object::getHealthBoxPosition`'s height above the object's position:
/// the geometry's top plus 10, and 20 more for a `KINDOF_MOB_NEXUS`.
pub fn health_box_lift(max_height_above_position: f32, mob_nexus: bool) -> f32 {
    let mut z = max_height_above_position + 10.0;
    if mob_nexus {
        z += 20.0;
    }
    z
}

/// `W3DLogicalScreenToPixelScreen`'s whole pixel for a projected point.
pub fn screen_pixel(p: [f32; 2]) -> [i32; 2] {
    [p[0].floor() as i32, p[1].floor() as i32]
}

/// `computeHealthRegion`: `lo` and `hi` corners `[lo.x, lo.y, hi.x, hi.y]`
/// around the health box position's pixel, the width divided by the zoom
/// and the height fixed at 3.
pub fn health_region(center: [i32; 2], box_width: f32, zoom: f32) -> [i32; 4] {
    let width = box_width * (1.0 / zoom);
    let height = 3.0f32;
    let lo_x = (center[0] as f32 - width * 0.45) as i32;
    let lo_y = (center[1] as f32 - height * 0.5) as i32;
    [
        lo_x,
        lo_y,
        (lo_x as f32 + width) as i32,
        (lo_y as f32 + height) as i32,
    ]
}

/// What `drawHealthBar` colours a bar by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarState {
    /// Health over maximum health.
    pub ratio: f32,
    /// Under construction, or disabled other than `DISABLED_HELD`: blue to
    /// cyan.
    pub blue: bool,
    /// The body's damage state (`BODY_*`).
    pub damage_state: u8,
}

/// `GameMakeColor` of a `Real` channel: the integer part.
fn channel(c: f32) -> u8 {
    c as i32 as u8
}

/// `drawHealthBar`'s fill and outline colours, as 8-bit RGB.
pub fn health_colours(state: BarState) -> ([u8; 3], [u8; 3]) {
    let r = state.ratio;
    if state.blue {
        return ([0, channel(r * 255.0), 255], [0, channel(r * 128.0), 128]);
    }
    let (mut red, mut green) = if r >= 0.5 {
        (1.0 - ((r - 0.5) / 0.5), 1.0)
    } else {
        (1.0, 1.0 - ((0.5 - r) / 0.5))
    };
    let out = (red * 0.5, green * 0.5);
    if state.damage_state == BODY_REALLYDAMAGED {
        // The colour averaged with red.
        red = (1.0 + red) * 0.5;
        green *= 0.5;
    } else if state.damage_state != BODY_DAMAGED {
        // The colour averaged with green.
        green = (1.0 + green) * 0.5;
        red *= 0.5;
    }
    // `255.0 * channel` in double, then the `Int` parameter's truncation.
    let c = |v: f32| (255.0f64 * f64::from(v)) as i32 as u8;
    ([c(red), c(green), 0], [c(out.0), c(out.1), 0])
}

fn rgba(c: [u8; 3]) -> [f32; 4] {
    [
        f32::from(c[0]) / 255.0,
        f32::from(c[1]) / 255.0,
        f32::from(c[2]) / 255.0,
        1.0,
    ]
}

/// `drawHealthBar`: a one pixel outline around the region (at least 3
/// high) and the bar filled inside it by the health ratio.
pub fn draw_health_bar(frame: &mut HudFrame, region: [i32; 4], state: BarState) {
    let (fill, outline) = health_colours(state);
    let width = (region[2] - region[0]) as f32;
    let height = ((region[3] - region[1]) as f32).max(3.0);
    let (x, y) = (region[0] as f32, region[1] as f32);
    frame.frame(x, y, width, height, 1.0, rgba(outline));
    frame.rect(
        x + 1.0,
        y + 1.0,
        (width - 2.0) * state.ratio,
        height - 2.0,
        rgba(fill),
    );
}

/// `drawVeterancy`'s top left corner: the health box position's pixel
/// moved right by half the box width at `1.3 / zoom`, plus one.
pub fn veterancy_origin(center: [i32; 2], box_width: f32, zoom: f32) -> [f32; 2] {
    let scale = 1.3 / zoom;
    let x = (center[0] as f32 + box_width * scale * 0.5) as i32;
    [(x + 1) as f32, (center[1] + 1) as f32]
}

/// A mapped image and its `getImageWidth`/`getImageHeight`.
#[derive(Debug, Clone)]
pub struct Icon {
    pub image: ImageRef,
    pub size: [f32; 2],
}

/// `drawVeterancy`: `s_veterancyImage[level]` (`SCVeter1` to `SCVeter3`,
/// none for a regular) at its own size.
pub fn draw_veterancy(
    frame: &mut HudFrame,
    icons: &[Option<Icon>; 3],
    level: usize,
    origin: [f32; 2],
) {
    let Some(Some(icon)) = level.checked_sub(1).and_then(|i| icons.get(i)) else {
        return;
    };
    frame.image(
        &icon.image,
        origin[0],
        origin[1],
        icon.size[0],
        icon.size[1],
        [1.0, 1.0, 1.0, 1.0],
    );
}

/// `CONTROLBAR:UnderConstructionDesc` (`Building: %.0f%%`) with the
/// construction percent.
pub fn construct_text(format: &str, percent: f32) -> String {
    format
        .replacen("%.0f", &format!("{percent:.0}"), 1)
        .replace("%%", "%")
}

/// `drawConstructPercent`: the text centred on the geometry centre's pixel,
/// white over a black drop shadow; nothing left of the screen's first
/// column.
pub fn draw_construct_percent(frame: &mut HudFrame, center: [i32; 2], text: &str, scale: f32) {
    if center[0] < 1 {
        return;
    }
    let x = center[0] as f32 - (HudFrame::text_width(text, scale) / 2.0).trunc();
    let y = center[1] as f32;
    frame.text(x + 1.0, y + 1.0, scale, text, [0.0, 0.0, 0.0, 1.0]);
    frame.text(x, y, scale, text, [1.0, 1.0, 1.0, 1.0]);
}

/// `TheTacticalView->getZoom()`: `W3DView` keeps the camera at
/// `m_cameraOffset.z * m_zoom` above the map's zero, where the offset is
/// `CameraHeight` above the starting ground level (at most 120).
pub fn zoom(ground: f32, height_above_ground: f32, camera_height: f32) -> f32 {
    let offset = ground.min(120.0) + camera_height;
    if offset <= 0.0 {
        return 1.0;
    }
    (ground + height_above_ground) / offset
}

/// `GameData.ini`'s ammo pip placement: `AmmoPipWorldOffset`, added to
/// the object's position over its geometry's top, and
/// `AmmoPipScreenOffset`'s `y`, a multiple of the bounding sphere radius;
/// and the same pair for the container pips (`ContainerPip...`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AmmoPipPlace {
    pub world: [f32; 3],
    pub screen_y: f32,
    pub container_world: [f32; 3],
    pub container_screen_y: f32,
}

impl AmmoPipPlace {
    pub fn load(fs: &mut iron_dunes_formats::vfs::FileSystem) -> Self {
        let mut data = iron_dunes_data::GameData::default();
        for name in [
            &b"Data\\INI\\Default\\GameData.ini"[..],
            b"Data\\INI\\GameData.ini",
        ] {
            let mut bytes = Vec::new();
            if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
                let _ = data.load_ini(&bytes, iron_dunes_formats::ini::LoadType::Overwrite, None);
            }
        }
        let g = &data.global_data;
        Self {
            world: [
                g.ammo_pip_world_offset.x,
                g.ammo_pip_world_offset.y,
                g.ammo_pip_world_offset.z,
            ],
            screen_y: g.ammo_pip_screen_offset.y,
            container_world: [
                g.container_pip_world_offset.x,
                g.container_pip_world_offset.y,
                g.container_pip_world_offset.z,
            ],
            container_screen_y: g.container_pip_screen_offset.y,
        }
    }
}

/// `GeometryInfo::getBoundingSphereRadius`.
pub fn bounding_sphere_radius(geometry_type: &str, major: f32, minor: f32, height: f32) -> f32 {
    let half = height * 0.5;
    match geometry_type {
        "SPHERE" => major,
        "CYLINDER" => half.max(major),
        _ => (major * major + minor * minor + half * half).sqrt(),
    }
}

/// `Drawable::drawAmmo`: `numTotal` pips left-aligned with the health bar
/// from the pip position's row (moved by `screen_offset` pixels), the first
/// `numFull` full (`SCPAmmoFull`) and the rest empty (`SCPAmmoEmpty`), each
/// the empty image's size and a pixel apart.
pub fn draw_ammo(
    frame: &mut HudFrame,
    icons: &[Option<Icon>; 2],
    region: [i32; 4],
    pip_y: i32,
    screen_offset: f32,
    (total, full): (i32, i32),
) {
    let [Some(full_icon), Some(empty_icon)] = icons else {
        return;
    };
    let (w, h) = (empty_icon.size[0] as i32, empty_icon.size[1] as i32);
    let mut x = region[0];
    let y = pip_y + screen_offset as i32;
    for i in 0..total {
        let icon = if i < full { full_icon } else { empty_icon };
        frame.image(
            &icon.image,
            x as f32,
            (y + 1) as f32,
            w as f32,
            h as f32,
            [1.0, 1.0, 1.0, 1.0],
        );
        x += w + 1;
    }
}

/// `Drawable::drawContained`: `numTotal` pips left-aligned with the health
/// bar from the pip position's row, the first `numFull` full
/// (`SCPPipFull`), green for the first `numInfantry` and blue past them, the
/// rest empty (`SCPPipEmpty`) a pixel lower; each the empty image's size
/// and a pixel apart. Nothing while empty.
pub fn draw_contained(
    frame: &mut HudFrame,
    icons: &[Option<Icon>; 2],
    region: [i32; 4],
    pip_y: i32,
    screen_offset: f32,
    (total, full, infantry): (i32, i32, usize),
) {
    let [Some(full_icon), Some(empty_icon)] = icons else {
        return;
    };
    if full == 0 {
        return;
    }
    let (w, h) = (empty_icon.size[0] as i32, empty_icon.size[1] as i32);
    let mut x = region[0];
    let y = pip_y + screen_offset as i32;
    for i in 0..total {
        if i < full {
            let colour = if (i as usize) < infantry {
                [0.0, 1.0, 0.0, 1.0]
            } else {
                [0.0, 0.0, 1.0, 1.0]
            };
            frame.image(
                &full_icon.image,
                x as f32,
                y as f32,
                w as f32,
                h as f32,
                colour,
            );
        } else {
            frame.image(
                &empty_icon.image,
                x as f32,
                (y + 1) as f32,
                w as f32,
                h as f32,
                [1.0, 1.0, 1.0, 1.0],
            );
        }
        x += w + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_width_follows_the_geometry() {
        // An infantryman's small cylinder: the 20 minimum, doubled.
        assert_eq!(health_box_width(6.0, 6.0, false), Some(40.0));
        // A barracks box.
        assert_eq!(health_box_width(32.0, 30.0, false), Some(124.0));
        // Capped at 150 before doubling.
        assert_eq!(health_box_width(120.0, 100.0, false), Some(300.0));
        assert_eq!(health_box_width(10.0, 10.0, true), None);
    }

    #[test]
    fn the_region_is_left_of_centre_and_three_high() {
        assert_eq!(health_region([400, 300], 40.0, 1.0), [382, 298, 422, 301]);
        // Zoomed out a third: a narrower bar.
        let r = health_region([400, 300], 40.0, 4.0 / 3.0);
        assert_eq!(r, [386, 298, 416, 301]);
    }

    #[test]
    fn colours_match_drawhealthbar() {
        // Full and pristine: green averaged with green.
        let (fill, outline) = health_colours(BarState {
            ratio: 1.0,
            blue: false,
            damage_state: 0,
        });
        assert_eq!(fill, [0, 255, 0]);
        assert_eq!(outline, [0, 127, 0]);
        // Half, damaged: yellow, as computed.
        let (fill, outline) = health_colours(BarState {
            ratio: 0.5,
            blue: false,
            damage_state: BODY_DAMAGED,
        });
        assert_eq!(fill, [255, 255, 0]);
        assert_eq!(outline, [127, 127, 0]);
        // A quarter, really damaged: averaged with red.
        let (fill, _) = health_colours(BarState {
            ratio: 0.25,
            blue: false,
            damage_state: BODY_REALLYDAMAGED,
        });
        assert_eq!(fill, [255, 63, 0]);
        // Under construction at 40%: blue to cyan.
        let (fill, outline) = health_colours(BarState {
            ratio: 0.4,
            blue: true,
            damage_state: 0,
        });
        assert_eq!(fill, [0, 102, 255]);
        assert_eq!(outline, [0, 51, 128]);
    }

    #[test]
    fn construction_text_formats_the_percent() {
        assert_eq!(construct_text("Building: %.0f%%", 42.6), "Building: 43%");
    }

    #[test]
    fn veterancy_sits_right_of_the_box_centre() {
        assert_eq!(veterancy_origin([400, 300], 40.0, 1.0), [427.0, 301.0]);
    }

    #[test]
    fn zoom_is_one_at_the_camera_height() {
        assert!((zoom(10.0, 232.0, 232.0) - 1.0).abs() < 1e-6);
        assert!(zoom(10.0, 310.0, 232.0) > 1.3);
        // The ground level is capped at 120.
        assert!((zoom(200.0, 152.0, 232.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_bounding_sphere_follows_the_geometry() {
        assert_eq!(bounding_sphere_radius("SPHERE", 5.0, 5.0, 5.0), 5.0);
        assert_eq!(bounding_sphere_radius("CYLINDER", 4.0, 4.0, 20.0), 10.0);
        assert_eq!(bounding_sphere_radius("BOX", 3.0, 4.0, 0.0), 5.0);
    }

    #[test]
    fn ammo_pips_are_a_pixel_apart_from_the_bar_start() {
        let icon = |t| {
            Some(Icon {
                image: ImageRef {
                    texture: t,
                    lo: [0.0, 0.0],
                    hi: [1.0, 1.0],
                },
                size: [5.0, 10.0],
            })
        };
        let mut frame = HudFrame::new(800.0, 600.0, false);
        draw_ammo(
            &mut frame,
            &[icon(5), icon(6)],
            [100, 0, 140, 3],
            50,
            0.0,
            (4, 1),
        );
        assert!(!frame.is_empty());
        let mut none = HudFrame::new(800.0, 600.0, false);
        draw_ammo(
            &mut none,
            &[None, icon(6)],
            [100, 0, 140, 3],
            50,
            0.0,
            (4, 1),
        );
        assert!(none.is_empty());
    }

    #[test]
    fn icons_draw() {
        let mut frame = HudFrame::new(800.0, 600.0, false);
        let state = BarState {
            ratio: 0.7,
            blue: false,
            damage_state: 0,
        };
        draw_health_bar(&mut frame, health_region([400, 300], 40.0, 1.0), state);
        draw_construct_percent(&mut frame, [400, 300], "Building: 5%", 1.5);
        assert!(!frame.is_empty());
        let mut empty = HudFrame::new(800.0, 600.0, false);
        draw_construct_percent(&mut empty, [0, 300], "Building: 5%", 1.5);
        draw_veterancy(&mut empty, &[None, None, None], 2, [0.0, 0.0]);
        assert!(empty.is_empty());
    }
}
