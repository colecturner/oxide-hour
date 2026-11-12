//! The drawing of one frame: the shaded terrain under every live object.

use iron_dunes_data::thing::KIND_OF_NAMES;
use iron_dunes_logic::object::{NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_viewer::{darken, player_rgb, render_terrain, Image, MapView, MAP_XY_FACTOR};

fn kind_bit(name: &str) -> u128 {
    1 << KIND_OF_NAMES
        .iter()
        .position(|kind| *kind == name)
        .expect("a KindOf name")
}

/// The fixed state of the drawing: the view and the terrain under it.
pub struct Canvas {
    pub view: MapView,
    terrain: Image,
}

impl Canvas {
    pub fn new(height_map: &WorldHeightMap, ctx: &NewObjectContext<'_>, scale: f32) -> Self {
        let (cells_x, cells_y) = height_map.boundaries.first().copied().unwrap_or((
            height_map.width - 2 * height_map.border_size,
            height_map.height - 2 * height_map.border_size,
        ));
        let mut view = MapView {
            border: height_map.border_size,
            cells_x,
            cells_y,
            scale,
        };
        // yuv420p needs even sides; trim a cell's fraction if needed.
        while !view.width().is_multiple_of(2) {
            view.cells_x -= 1;
        }
        while !view.height().is_multiple_of(2) {
            view.cells_y -= 1;
        }
        let terrain = ctx.terrain;
        let terrain = render_terrain(
            &view,
            |x, y| terrain.map_or(0.0, |t| t.ground_height(x, y)),
            |x, y| terrain.is_some_and(|t| t.is_underwater(x, y).unwrap_or(false)),
        );
        Self { view, terrain }
    }

    pub fn draw(
        &self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        frame: u32,
        progress: f32,
    ) -> Image {
        let mut image = self.terrain.clone();
        let (structure, projectile, shrub) = (
            kind_bit("STRUCTURE"),
            kind_bit("PROJECTILE"),
            kind_bit("SHRUBBERY") | kind_bit("OPTIMIZED_TREE"),
        );
        let air = kind_bit("AIRCRAFT");
        let px_per_world = self.view.scale / MAP_XY_FACTOR;
        // Back to front: trees, structures, ground units, aircraft, shots.
        for pass in 0..5 {
            for &index in &list.registered {
                let object = &list.objects[index];
                if object.status & OBJECT_STATUS_DESTROYED != 0 || object.contained_by.is_some() {
                    continue;
                }
                let kind = ctx.things.templates[object.template].kind_of;
                let layer = if kind & shrub != 0 {
                    0
                } else if kind & structure != 0 {
                    1
                } else if kind & projectile != 0 {
                    4
                } else if kind & air != 0 {
                    3
                } else {
                    2
                };
                if layer != pass {
                    continue;
                }
                let team = &ctx.teams.teams[object.team];
                let owner = ctx.teams.prototypes[team.prototype].owner;
                let rgb = ctx
                    .players
                    .players
                    .get(owner)
                    .map_or([150, 150, 150], |p| player_rgb(p.color));
                let (x, y) = self.view.to_pixel(object.position[0], object.position[1]);
                let radius = object.geometry.major_radius * px_per_world;
                match layer {
                    0 => image.fill_circle(x, y, radius.min(1.5), [58, 82, 44]),
                    1 => image.fill_square(x, y, radius, rgb, Some(darken(rgb))),
                    4 => image.fill_circle(x, y, 0.8, [255, 236, 120]),
                    _ => {
                        image.fill_circle(x, y, radius.max(1.5) + 0.8, darken(rgb));
                        image.fill_circle(x, y, radius.max(1.5), rgb);
                    }
                }
            }
        }
        let text_size = (self.view.scale.round() as i32 - 1).max(2);
        let seconds = frame / 30;
        let label = format!("{frame} {}:{:02}", seconds / 60, seconds % 60);
        image.draw_text(4, 4, text_size, &label, [255, 255, 255]);
        let bar = (image.width as f32 * progress.clamp(0.0, 1.0)) as i32;
        for x in 0..bar {
            for dy in 1..=2 {
                image.set(x, image.height as i32 - dy, [255, 255, 255]);
            }
        }
        image
    }
}
