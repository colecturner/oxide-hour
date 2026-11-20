//! What the window draws over the world besides models: the selection's
//! paths, rally points and rings (as boxes), the timed UI messages, the
//! stop banner, and the HUD frame ([`App::hud_frame`]) that gathers the
//! command bar, radar, tooltips, messages and timers for one redraw.

use super::*;

/// The selected objects' waypoint paths and rally lines.
///
/// - `W3DWaypointBuffer::drawWaypoints` in waypoint mode: a unit's line
///   runs from it through its goal path from the current index
///   (`AIFollowPathState`'s), each point with a node.
/// - Otherwise each locally controlled object with an exit interface draws
///   its rally line ([`rally_line::rally_line`]).
pub(super) fn selection_paths(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    own: &[usize],
) -> (Vec<Vec<Vec3>>, Vec<rally_line::RallyLine>) {
    let ignored = kind_bit("IGNORED_IN_GUI");
    let mut waypoints = Vec::new();
    let mut rallies = Vec::new();
    for &i in own {
        let o = &list.objects[i];
        if ctx.things.templates[o.template].kind_of & ignored != 0 {
            continue;
        }
        if let Some(m) = oxide_hour_logic::pathfind::ai_module(list, i) {
            if let ModuleState::Ai(ai) = &o.modules[m].state {
                if let Some(machine) = &ai.machine {
                    if let AiStateId::FollowPath(f) = &machine.state {
                        let from = f.index.max(0) as usize;
                        if f.index >= 0 && from < machine.goal_path.len() {
                            let mut points = vec![o.position];
                            points.extend(machine.goal_path[from..].iter().copied());
                            waypoints.push(points);
                        }
                    }
                }
            }
        }
        if let Some(rally) = o.modules.iter().find_map(|m| m.rally_point) {
            rallies.extend(rally_line::rally_line(list, ctx, i, rally));
        }
    }
    (waypoints, rallies)
}

/// A line on the ground of thin boxes, `W3DWaypointBuffer`'s colour.
pub(super) fn path_boxes(
    out: &mut Vec<BoxInstance>,
    points: &[Vec3],
    grid: &HeightGrid,
    nodes: bool,
) {
    const COLOUR: [f32; 3] = [0.25, 0.5, 1.0];
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let length = flat(a, b);
        if length < 0.5 {
            continue;
        }
        // Pieces short enough to follow the ground.
        let pieces = (length / 20.0).ceil().max(1.0) as usize;
        let angle = (b[1] - a[1]).atan2(b[0] - a[0]);
        for k in 0..pieces {
            let t = (k as f32 + 0.5) / pieces as f32;
            let (x, y) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
            out.push(BoxInstance {
                center: [x, y, grid.at(x, y) + 1.0],
                half: [length / pieces as f32 / 2.0, 0.75, 0.3],
                angle,
                colour: COLOUR,
            });
        }
    }
    if nodes {
        for p in points.iter().skip(1) {
            ring(out, [p[0], p[1], grid.at(p[0], p[1])], 4.0, COLOUR);
        }
    }
}

/// The models drawn with the selection's paths: `W3DWaypointBuffer`'s
/// `SCMNode` ("the little hockey puck") at each rally line node and, in
/// waypoint mode, at each waypoint after the unit; and
/// `ControlBar::showRallyPoint`'s `RallyPointMarker` (`SCMRally`, its
/// animation looping) at the rally point, turned downwind
/// (`GameData`'s `DownwindAngle`) in the local player's colour.
#[derive(Debug, Clone, Default)]
pub(crate) struct PathModels {
    pub(super) rally: (Vec<ModelInstance>, Vec<Rows>),
    pub(super) waypoint: (Vec<ModelInstance>, Vec<Rows>),
}

/// `GameData.ini`'s `DownwindAngle`.
pub(super) const DOWNWIND_ANGLE: f32 = -0.785;

pub(super) fn path_models(
    library: &mut ModelLibrary,
    fs: &mut FileSystem,
    waypoints: &[Vec<Vec3>],
    rallies: &[rally_line::RallyLine],
    marker: Option<(Vec3, [f32; 3], u32)>,
) -> Option<PathModels> {
    let node = library.named_model(fs, b"SCMNode")?;
    let place = |library: &ModelLibrary,
                 out: &mut (Vec<ModelInstance>, Vec<Rows>),
                 model: u32,
                 at: Vec3,
                 angle: f32,
                 house: [f32; 3],
                 anim: Option<(&oxide_hour_formats::w3d_anim::Animation, f32)>| {
        let (s, c) = angle.sin_cos();
        let root: Rows = [
            [c, -s, 0.0, at[0]],
            [s, c, 0.0, at[1]],
            [0.0, 0.0, 1.0, at[2]],
        ];
        let bone_base = out.1.len() as u32;
        library.skeleton(model).pose(&root, anim, &[], &mut out.1);
        out.0.push(ModelInstance {
            model,
            bone_base,
            house,
            opacity: 1.0,
            heat: 0.0,
            heat_only: false,
            tint: [0.0; 3],
            treads: None,
            infantry: false,
        });
    };
    let mut models = PathModels::default();
    for line in rallies {
        for &p in &line.nodes {
            place(library, &mut models.rally, node, p, 0.0, [1.0; 3], None);
        }
    }
    for path in waypoints {
        for &p in path.iter().skip(1) {
            place(library, &mut models.waypoint, node, p, 0.0, [1.0; 3], None);
        }
    }
    if let Some((at, colour, frame)) = marker {
        if let Some(model) = library.named_model(fs, b"SCMRally") {
            let anim = library.animation(fs, b"SCMRally.SCMRally");
            // A looping animation on the logic's clock.
            let pose = anim.map(|a| {
                let a = library.anim(a);
                let frames = a.num_frames.max(1) as f32;
                let at = frame as f32 / 30.0 * a.frame_rate;
                (a, at % frames)
            });
            place(
                library,
                &mut models.rally,
                model,
                at,
                DOWNWIND_ANGLE,
                colour,
                pose,
            );
        }
    }
    Some(models)
}

/// `ControlBar::showRallyPoint`'s marker, drawn as a ring and a post
/// when its model does not load.
pub(super) fn rally_marker(out: &mut Vec<BoxInstance>, p: Vec3, grid: &HeightGrid) {
    let ground = grid.at(p[0], p[1]);
    ring(out, [p[0], p[1], ground], 6.0, [0.25, 0.5, 1.0]);
    out.push(BoxInstance {
        center: [p[0], p[1], ground + 7.0],
        half: [0.5, 0.5, 7.0],
        angle: 0.0,
        colour: [0.8, 0.85, 1.0],
    });
    out.push(BoxInstance {
        center: [p[0] + 2.5, p[1], ground + 12.0],
        half: [2.5, 0.2, 2.0],
        angle: 0.0,
        colour: [0.25, 0.5, 1.0],
    });
}

/// One line of `InGameUI`'s message area.
#[derive(Debug, Clone)]
pub(super) struct UiMessage {
    pub(super) text: String,
    pub(super) colour: [f32; 3],
    /// The logic frame it came at.
    pub(super) frame: u32,
}

/// InGameUI.ini's `MessageDelayMS`.
pub(super) const MESSAGE_DELAY_MS: u32 = 75_000;

/// `MAX_UI_MESSAGES`.
pub(super) const MAX_UI_MESSAGES: usize = 6;
/// Community `Pathfinder::forceCleanCells`' label and the text it
/// substitutes when the game text has none.
pub(super) const PATHFINDING_FAILOVER_LABEL: &str = "GUI:PathfindingCrashPrevented";
pub(super) const PATHFINDING_FAILOVER_TEXT: &str =
    "A pathfinding crash was prevented at frame %u, now switching to the crash fixed pathfinding.";

/// `FETCH_OR_SUBSTITUTE_FORMAT` of the failover's label, its `%u` the
/// frame.
pub(super) fn failover_message(text: Option<&GameText>, frame: u32) -> String {
    let format = text
        .map(|t| t.fetch(PATHFINDING_FAILOVER_LABEL.as_bytes()))
        .filter(|(_, found)| *found)
        .map_or_else(
            || PATHFINDING_FAILOVER_TEXT.to_owned(),
            |(text, _)| String::from_utf16_lossy(&text),
        );
    format.replacen("%u", &frame.to_string(), 1)
}

/// A message's alpha `age` frames on (`InGameUI::update`): the timeout is
/// `MessageDelayMS / LOGICFRAMES_PER_SECOND / 1000` in integers, 2 frames
/// for the 75000 of InGameUI.ini; after it, each frame takes
/// `REAL_TO_INT(age * 0.01)` off the alpha, until 0 removes the line.
pub(super) fn message_alpha(age: u32, delay_ms: u32) -> u8 {
    let timeout = delay_ms / 30 / 1000;
    let mut a: i32 = 255;
    for k in (timeout + 1)..=age {
        a -= (k as f32 * 0.01) as i32;
        if a <= 0 {
            return 0;
        }
    }
    a as u8
}

/// A ring of thin boxes on the ground around `center`.
pub(super) fn ring(out: &mut Vec<BoxInstance>, center: Vec3, radius: f32, colour: [f32; 3]) {
    const SEGMENTS: usize = 20;
    let half = radius * std::f32::consts::PI / SEGMENTS as f32 * 1.05;
    for i in 0..SEGMENTS {
        let a = i as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
        out.push(BoxInstance {
            center: [
                center[0] + radius * a.cos(),
                center[1] + radius * a.sin(),
                center[2] + 0.5,
            ],
            half: [half, 0.6, 0.4],
            angle: a + std::f32::consts::FRAC_PI_2,
            colour,
        });
    }
}

/// `text` cut to fit `width` pixels at `scale`, ending in "..." when cut.
pub(super) fn fit_text(text: &str, width: f32, scale: f32) -> String {
    if crate::hud::HudFrame::text_width(text, scale) <= width {
        return text.to_owned();
    }
    let mut cut: String = text.to_owned();
    while !cut.is_empty() && crate::hud::HudFrame::text_width(&format!("{cut}..."), scale) > width {
        cut.pop();
    }
    format!("{cut}...")
}

/// The port's banner for a game whose logic stopped before it had a
/// result (not in retail, which crashes instead): the reason, the stop
/// report's path and how to leave, across the middle of the screen, so a
/// fullscreen game with no visible title or console still says why it
/// froze.
pub(super) fn draw_stop_banner(
    frame: &mut crate::hud::HudFrame,
    w: f32,
    h: f32,
    message: &str,
    report: Option<&Path>,
) {
    let scale = 2.0 * h / 800.0;
    let line_h = 14.0 * scale;
    let mut lines = vec![
        "THE GAME HAS STOPPED".to_owned(),
        message.trim_start_matches("error: ").to_owned(),
    ];
    if let Some(path) = report {
        lines.push(format!("Report: {}", path.display()));
        lines.push("Please send it with the game's replay (Replays\\LastReplay.rep).".to_owned());
    }
    lines.push("Press Esc to close the game.".to_owned());
    let top = h * 0.3;
    let tall = line_h * (lines.len() as f32 + 1.0);
    frame.rect(0.0, top, w, tall, [0.4, 0.0, 0.0, 0.9]);
    for (i, line) in lines.iter().enumerate() {
        let line = fit_text(line, w - 40.0 * scale, scale);
        let tw = crate::hud::HudFrame::text_width(&line, scale);
        frame.text(
            (w - tw) / 2.0,
            top + line_h * (i as f32 + 0.75),
            scale,
            &line,
            [1.0, 1.0, 1.0, 1.0],
        );
    }
}

#[cfg(test)]
mod stop_banner_tests {
    use super::fit_text;
    use crate::hud::HudFrame;

    #[test]
    fn a_stop_message_is_cut_to_the_banner_width() {
        assert_eq!(fit_text("short", 1000.0, 1.0), "short");
        let long = "the damage state callback of SomeVeryLongModuleName is not ported ".repeat(8);
        let width = 300.0;
        let cut = fit_text(&long, width, 1.0);
        assert!(cut.ends_with("..."), "{cut}");
        assert!(HudFrame::text_width(&cut, 1.0) <= width, "{cut}");
        assert!(long.starts_with(cut.trim_end_matches("...")));
    }
}

impl App {
    /// `OCLTimerWindow`: `OCLTimerProgressBar`, then over it
    /// `OCLTimerStaticText` (`HEADERTEMPLATE = "MinorTitle"`, Arial 14
    /// through `adjustFontSize`), left at its 7-pixel margin and centred
    /// down, white with a black drop.
    pub(super) fn draw_ocl_timer(
        &self,
        frame: &mut HudFrame,
        chrome: &crate::chrome::Chrome,
        timer: &controlbar::OclTimer,
        sw: f32,
        sh: f32,
    ) {
        if let Some(rect) = chrome.rect("OCLTimerProgressBar", sw, sh) {
            controlbar::draw_progress_bar(frame, rect, timer.progress());
        }
        let Some([x, y, _, h]) = chrome.rect("OCLTimerStaticText", sw, sh) else {
            return;
        };
        let format = self
            .csf(b"CONTROLBAR:OCLTimerDesc")
            .unwrap_or_else(|| "%d:%d".into());
        let padded = self
            .csf(b"CONTROLBAR:OCLTimerDescWithPadding")
            .unwrap_or_else(|| "%d:0%d".into());
        let text = timer.text(&format, &padded);
        let scale = crate::font::adjusted_point_scale(14, sw);
        let (tx, ty) = (x + 7.0, y + (h - 7.0 * scale) / 2.0);
        frame.text(tx + 1.0, ty + 1.0, scale, &text, [0.0, 0.0, 0.0, 1.0]);
        frame.text(
            tx,
            ty,
            scale,
            &text,
            [254.0 / 255.0, 254.0 / 255.0, 254.0 / 255.0, 1.0],
        );
    }

    /// The frame's boxes plus the drag box and the rally markers, and the
    /// waypoint and rally lines, which draw over the scene
    /// (`W3DWaypointBuffer`'s additive, `PASS_ALWAYS` line).
    pub(super) fn overlay_boxes(&self) -> (Vec<BoxInstance>, Vec<BoxInstance>) {
        let Some(latest) = &self.latest else {
            return (Vec::new(), Vec::new());
        };
        let mut boxes = latest.drawn.boxes.clone();
        let mut lines = Vec::new();
        // Waypoint mode while Alt is held, else the rally lines; the marker
        // shows for a single selected object (`populateCommand`).
        let rings = latest.path_models.is_none();
        if self.alt {
            for path in &latest.waypoints {
                path_boxes(&mut lines, path, &self.grid, false);
                for p in path.iter().skip(1).filter(|_| rings) {
                    ring(
                        &mut boxes,
                        [p[0], p[1], self.grid.at(p[0], p[1])],
                        4.0,
                        [0.25, 0.5, 1.0],
                    );
                }
            }
        } else {
            for line in &latest.rallies {
                path_boxes(&mut lines, &line.points, &self.grid, false);
                for p in line.nodes.iter().filter(|_| rings) {
                    ring(
                        &mut boxes,
                        [p[0], p[1], self.grid.at(p[0], p[1])],
                        4.0,
                        [0.25, 0.5, 1.0],
                    );
                }
            }
            if rings && latest.selected.len() == 1 {
                if let Some(end) = latest.rallies.first().and_then(|l| l.points.last()) {
                    rally_marker(&mut boxes, *end, &self.grid);
                }
            }
        }
        // Retail marks a selected object with its health bar
        // (`Drawable::drawIconUI`) and no ring on the ground.
        if let Some(a) = self.drag {
            let b = self.cursor;
            if (a[0] - b[0]).abs() + (a[1] - b[1]).abs() > 6.0 {
                let corners = [a, [b[0], a[1]], b, [a[0], b[1]], a];
                for edge in corners.windows(2) {
                    for i in 0..24 {
                        let t = i as f32 / 24.0;
                        let px = [
                            edge[0][0] + (edge[1][0] - edge[0][0]) * t,
                            edge[0][1] + (edge[1][1] - edge[0][1]) * t,
                        ];
                        if let Some(p) = self.ground(px) {
                            boxes.push(BoxInstance {
                                center: [p[0], p[1], p[2] + 0.5],
                                half: [1.2, 1.2, 0.5],
                                angle: 0.0,
                                colour: [0.85, 1.0, 0.85],
                            });
                        }
                    }
                }
            }
        }
        (boxes, lines)
    }

    /// The HUD: resources, health bars, the placement footprint and the
    /// command bar.
    pub(super) fn hud_frame(&mut self, view: &View, view_proj: &[f32; 16], srgb: bool) -> HudFrame {
        // The HUD covers the screen; the tactical view only its top rows
        // while the control bar shows. Below the view's viewport nothing
        // 3D is drawn: the cleared back buffer shows under the bar.
        let screen_wh = self.screen_size();
        let mut frame = HudFrame::new(screen_wh[0], screen_wh[1], srgb);
        if view.height < screen_wh[1] {
            frame.rect(
                0.0,
                view.height,
                screen_wh[0],
                screen_wh[1] - view.height,
                [0.0, 0.0, 0.0, 1.0],
            );
        }
        // `InGameUI::m_mousedOverDrawableID`: the object under the cursor
        // while the left button is up and no window is under it
        // (`SelectionTranslator`'s `MSG_MOUSEOVER_DRAWABLE_HINT`).
        let over_window = controlbar::hit(&self.layout, self.cursor).is_some()
            || self.generals.hit(self.cursor).is_some()
            || self.radar_point(self.cursor).is_some();
        let inside = self.cursor_inside || self.scripted();
        let moused_over = (inside && self.drag.is_none() && !over_window)
            .then(|| {
                self.pick_target(self.cursor)
                    .filter(|o| o.has_health)
                    .map(|o| o.id)
            })
            .flatten();
        *lock(&self.shared.mouseover) = moused_over;
        let now_ms = self.started.elapsed().as_millis() as u64;
        let moved = std::mem::take(&mut self.mouse_moved_since_draw);
        self.tip_timer
            .update(&self.tip_style, now_ms, moved, moused_over);
        // `getZoom` over the camera offset `initHeightForMap` sets. Retail's
        // health bars at the default view are `getHealthBoxDimensions`'s
        // full width (a ranger's 40 pixels over the start at 1024x768, not
        // 40 / 1.34), so the offset is the ground level plus
        // `MaxCameraHeight`: the eye, at the offset times the zoom, sits
        // where the default height puts it either way.
        let zoom = self
            .camera
            .map_or(1.0, |c| icons::zoom(c.ground, c.height, self.defaults[3]));
        let construct_format = self
            .csf(b"CONTROLBAR:UnderConstructionDesc")
            .unwrap_or_else(|| "Building: %.0f%%".into());
        let power_name = self
            .csf(b"CONTROLBAR:Power")
            .unwrap_or_else(|| "Power".into());
        let power_format = self
            .csf(b"CONTROLBAR:PowerDescription")
            .unwrap_or_else(|| "Current Power: %d \\n Required Power: %d".into());
        let Some(latest) = &self.latest else {
            return frame;
        };
        // The scripts' fade covers the 3D view, under the interface.
        self.script_ui
            .draw_fade(&mut frame, screen_wh[0], screen_wh[1]);
        if let Some(answer) = self.placement_answer() {
            let [r, g, b] = placement::tint(answer.legal);
            frame.world_quad(view_proj, answer.footprint, [r, g, b, 0.35]);
        }
        // `Anim2DCollection::update` (in `GameClient::update`, before the
        // drawing) steps every icon instance.
        self.icons.update(latest.frame);
        // `Drawable::drawIconUI` for each drawn object: the human sees
        // its own and what is not fogged.
        for o in latest.objects.iter().filter(|o| o.own || o.on_radar) {
            let center = o
                .health_box
                .and_then(|_| view.project(o.health_box_at))
                .map(icons::screen_pixel);
            // `drawHealthBar`: only for the selected and the moused-over.
            if let (Some(center), Some(width)) = (center, o.health_box) {
                let shown = latest.selected.contains(&o.id) || moused_over == Some(o.id);
                if shown && o.has_health && !o.force_attackable {
                    let region = icons::health_region(center, width, zoom);
                    let state = icons::BarState {
                        ratio: o.health,
                        blue: o.bar_blue,
                        damage_state: o.damage_state,
                    };
                    icons::draw_health_bar(&mut frame, region, state);
                }
            }
            // `drawConstructPercent`: `Building: n%` on a site being built.
            if let (Some(percent), false) = (o.construction, o.sold) {
                if let Some(px) = view.project(o.geometry_center) {
                    let text = icons::construct_text(&construct_format, percent);
                    // `DrawableCaptionFont`: Arial 10, adjusted.
                    let scale = crate::font::adjusted_point_scale(10, screen_wh[0]);
                    icons::draw_construct_percent(
                        &mut frame,
                        icons::screen_pixel(px),
                        &text,
                        scale,
                    );
                }
            }
            // The icons below draw only on the living (and `health_box`
            // is `None` for `KINDOF_IGNORED_IN_GUI`).
            if !o.has_health {
                continue;
            }
            let Some(width) = o.health_box else {
                continue;
            };
            // `drawHealing`, `drawBombed`, `drawEnthusiastic` and
            // `drawDisabled`: the region is missing off screen.
            let region = center.map(|c| icons::health_region(c, width, zoom));
            self.icons.draw_object(
                &mut frame,
                &latest.anims,
                o.id,
                &o.icon,
                region,
                latest.frame,
            );
            // `drawAmmo`: the human's selected or moused-over object,
            // its pips from the bar's left end.
            let shown = latest.selected.contains(&o.id) || moused_over == Some(o.id);
            if let (true, true, Some(region), Some(ammo)) = (shown, o.own, region, o.ammo) {
                if let Some(at) = view.project(o.ammo_at) {
                    icons::draw_ammo(
                        &mut frame,
                        &latest.ammo_icons,
                        region,
                        icons::screen_pixel(at)[1],
                        o.ammo_offset,
                        ammo,
                    );
                }
            }
            // `drawContained`, after `drawAmmo` and for the same objects.
            if let (true, true, Some(region), Some(pips)) = (shown, o.own, region, o.contained) {
                if let Some(at) = view.project(o.contained_at) {
                    icons::draw_contained(
                        &mut frame,
                        &latest.pip_icons,
                        region,
                        icons::screen_pixel(at)[1],
                        o.contained_offset,
                        pips,
                    );
                }
            }
            if let Some(center) = center {
                let origin = icons::veterancy_origin(center, width, zoom);
                icons::draw_veterancy(&mut frame, &latest.veterancy_icons, o.veterancy, origin);
            }
        }
        // A destroyed drawable's icons go with it.
        let alive: HashSet<ObjectId> = latest.objects.iter().map(|o| o.id).collect();
        self.icons.retain(&alive);
        // The message area (`InGameUI::draw`): oldest at the top, from
        // `MessagePosition`, a black drop shadow at the line's alpha.
        let now = latest.frame;
        self.messages
            .retain(|m| message_alpha(now.saturating_sub(m.frame), MESSAGE_DELAY_MS) > 0);
        // `MessagePosition` is the top of the line's cell; Arial 10's
        // capitals start 3 pixels below it (retail 1.04 at 1024x768: the
        // tops at y 13). `MessageBold`: a second stroke a pixel right.
        let mut y = 10.0 + 3.0;
        for m in self.messages.iter().rev() {
            let a = f32::from(message_alpha(now.saturating_sub(m.frame), MESSAGE_DELAY_MS)) / 255.0;
            for dx in [0.0, 1.0] {
                frame.text(11.0 + dx, y + 1.0, 1.5, &m.text, [0.0, 0.0, 0.0, a]);
            }
            for dx in [0.0, 1.0] {
                frame.text(
                    10.0 + dx,
                    y,
                    1.5,
                    &m.text,
                    [m.colour[0], m.colour[1], m.colour[2], a],
                );
            }
            y += 14.0;
        }
        // `doLetterBoxMode`'s `HideControlBar`: the bar, its radar and the
        // general's button go.
        let bar_shown = !self.script_ui.control_bar_hidden();
        if !bar_shown {
            // `ShowControlBar` brings it back in its default stage.
            self.bar_low = None;
        }
        let bar_low = self.bar_is_low();
        let chrome = latest.chrome.clone().filter(|_| bar_shown);
        let [sw, sh] = screen_wh;
        // `ControlBarParent`'s place, which every bar window follows.
        let bar_dy = chrome
            .as_ref()
            .map_or(0, |c| bar_master_dy(c, bar_low, sw, sh));
        if let Some(c) = &chrome {
            c.set_master_dy(bar_dy);
        }
        // `WIN_STATE_HILITED`: the HUD button the mouse is on, while no
        // menu holds the mouse.
        let hovering = (self.cursor_inside || self.scripted()) && !self.menus.is_open();
        let hud_hover = hovering.then(|| self.hud_push_at(self.cursor)).flatten();
        let bar_hover = hovering.then(|| self.hud_hit(self.cursor)).flatten();
        let pushed = self.hud_pushed;
        let command_pushed = match pushed {
            Some(HudPush::Command(i)) => Some(i),
            _ => None,
        };
        if let Some(chrome) = &chrome {
            // `ControlBar.wnd` in its windows' order: the scheme's
            // background parts, the command buttons, the radar, the
            // experience bar, the right HUD, the small buttons, the
            // foreground parts, then the general's button, the money, the
            // power window and the bar's toggle.
            chrome.draw_background(&mut frame, sw, sh);
            self.layout = match &latest.bar {
                Some(bar) => {
                    let layout = controlbar::layout_in(bar, chrome, sw, sh);
                    controlbar::draw_in(
                        &mut frame,
                        bar,
                        &layout,
                        chrome,
                        bar_hover,
                        command_pushed,
                    );
                    if let Some(timer) = &bar.ocl_timer {
                        self.draw_ocl_timer(&mut frame, chrome, timer, sw, sh);
                    }
                    layout
                }
                None => Layout {
                    panel: chrome.rect("ControlBarParent", sw, sh).unwrap_or_default(),
                    ..Layout::default()
                },
            };
            // `CB_CONTEXT_OBSERVER_LIST` and the info window.
            if let Some(view) = &latest.observer {
                self.observer.pressed = match pushed {
                    Some(HudPush::Observer(hit)) => Some(hit),
                    _ => None,
                };
                self.observer
                    .draw(&mut frame, chrome, view, sw, sh, self.cursor);
                // `winSetTooltip`: a player button names its player.
                if let Some(name) = self.observer.tooltip(self.cursor, view) {
                    let [cx, cy] = self.cursor;
                    controlbar::draw_text_tip(&mut frame, [cx, cy + 20.0], name, "", sw);
                }
            }
        } else {
            if bar_shown {
                controlbar::draw_resources(&mut frame, screen_wh[0], latest.money);
            }
            self.layout = match latest.bar.as_ref().filter(|_| bar_shown) {
                Some(bar) => {
                    let layout = controlbar::layout(bar, screen_wh[0], screen_wh[1]);
                    let hover = controlbar::hit(&layout, self.cursor);
                    controlbar::draw(&mut frame, bar, &layout, hover);
                    layout
                }
                None => Layout::default(),
            };
        }
        // The radar.
        let radar_area = chrome.as_ref().and_then(|c| c.radar_area(sw, sh));
        let panel = match radar_area {
            Some(area) => crate::chrome::radar_fit(area, self.extent),
            None => radar::panel(self.extent, screen_wh[1]),
        };
        let corners = self
            .camera
            .map(|c| radar::view_corners(view, c.ground, c.far().min(4000.0)));
        let radar_on = self.script_ui.radar_shown(latest.has_radar) || latest.radar_forced;
        if let (Some([x, y, w, h]), true) = (radar_area, radar_on) {
            // `W3DRadar::draw`'s black bars beside the map.
            frame.rect(x, y, w, h, [0.0, 0.0, 0.0, 1.0]);
        }
        if bar_shown {
            radar::draw(
                &mut frame,
                &panel,
                self.extent,
                corners,
                radar_on,
                self.radar_shroud.as_ref(),
                chrome.is_none(),
                &self.radar_events,
                latest.frame,
            );
            self.radar_panel = Some(panel);
        } else {
            self.radar_panel = None;
        }
        if let Some(chrome) = &chrome {
            // `GeneralsExp` precedes `ExpBarForeground` in ControlBar.wnd.
            if let Some(g) = latest.generals.as_ref().filter(|g| g.active) {
                chrome.draw_gen_exp(&mut frame, sw, sh, g.progress);
            }
            chrome.draw_exp_bar(&mut frame, sw, sh);
            // The observer's bar shows only the portrait
            // (`setPortraitByObject`).
            let observed = latest.observer_portrait.as_ref();
            let selected = latest.bar.is_some() || observed.is_some();
            let queued = latest.bar.as_ref().is_some_and(|b| !b.queue.is_empty());
            // A factory with a queue shows it (`ProductionQueueWindow`,
            // drawn with the buttons) over the right HUD's own image, with
            // `WinUnitSelected` hidden.
            let portrait = match &latest.bar {
                Some(b) => b.portrait.as_ref(),
                None => observed.and_then(|p| p.image.as_ref()),
            };
            let overlay = match &latest.bar {
                Some(b) => b.portrait_overlay.as_ref(),
                None => observed.and_then(|p| p.overlay.as_ref()),
            };
            chrome.draw_right_hud(&mut frame, sw, sh, selected && !queued, portrait, overlay);
            let cameos = match &latest.bar {
                Some(b) => Some(&b.upgrade_cameos),
                None => observed.map(|p| &p.upgrade_cameos),
            };
            if let Some(cameos) = cameos.filter(|_| selected && !queued) {
                controlbar::draw_upgrade_cameos(&mut frame, cameos, chrome, sw, sh);
            }
            if let Some(bar) = &latest.bar {
                controlbar::draw_queue_in(&mut frame, bar, &self.layout, Some(chrome), bar_hover);
            }
            // The small buttons' hilite and selection.
            let is =
                |p: Option<HudPush>, name: &str| matches!(p, Some(HudPush::Chrome(n)) if n == name);
            let look =
                |name: &str| crate::chrome::Look::enabled(is(hud_hover, name), is(pushed, name));
            chrome.draw_side_buttons(
                &mut frame,
                sw,
                sh,
                !latest.idle_workers.is_empty(),
                latest.observer.is_some(),
                &look,
            );
            chrome.draw_foreground(&mut frame, sw, sh);
            let general_lit = latest
                .generals
                .as_ref()
                .is_some_and(|g| self.generals.star.update(g.rank, g.points, latest.frame));
            // `onPlayerRankChanged` and `onPlayerSciencePurchasePointsChanged`:
            // `setGroup("ControlBarArrow")` while the input is enabled.
            let handler = self
                .transitions
                .get_or_insert_with(|| chrome.transitions.clone());
            handler.arrow = chrome.arrow_source(sw, sh);
            if std::mem::take(&mut self.generals.star.arrow)
                && self.script_ui.input_enabled
                && latest.observer.is_none()
            {
                handler.set_group("ControlBarArrow", false);
            }
            // `GadgetButtonSetHiliteImage`: the button shows
            // `GeneralButtonHightlited` while the mouse is over it, and
            // `GeneralButtonPushed` while it is held.
            let [cx, cy] = self.cursor;
            let on = |name: &str| {
                hovering
                    && chrome
                        .rect(name, sw, sh)
                        .is_some_and(|[x, y, w, h]| cx >= x && cx < x + w && cy >= y && cy < y + h)
            };
            let general_hover = latest
                .generals
                .as_ref()
                .is_some_and(|g| g.purchase.is_some())
                && on("ButtonGeneral");
            // `setControlBarSchemeByPlayer`: the observer's bar disables
            // the general's button (`winEnable(FALSE)`).
            let general_enabled = latest.observer.is_none();
            let top_look = |name: &str| match name {
                "ButtonGeneral" => crate::chrome::Look {
                    enabled: general_enabled,
                    ..crate::chrome::Look::enabled(
                        general_hover,
                        pushed == Some(HudPush::Generals(generals::Hit::Toggle)),
                    )
                },
                _ => crate::chrome::Look::enabled(on(name), false),
            };
            chrome.draw_top_buttons(&mut frame, sw, sh, general_lit, bar_low, &top_look);
            // `MoneyDisplay`: `GUI:ControlBarMoneyDisplay` centred in the
            // window, white with a black drop.
            if let Some([x, y, w, h]) = chrome.rect("MoneyDisplay", sw, sh) {
                let format = self
                    .csf(b"GUI:ControlBarMoneyDisplay")
                    .unwrap_or_else(|| "$ %d".into());
                // `InGameUI::update`'s `moneyPlayer`: the observer's
                // look-at player; with none the display is not set.
                let money = match &latest.observer {
                    Some(view) => self.observer.money(view),
                    None => Some(latest.money),
                };
                let text =
                    money.map_or_else(String::new, |m| format.replacen("%d", &m.to_string(), 1));
                // The window's `HEADERTEMPLATE = "LabelSmall"`: Arial 8,
                // through `adjustFontSize`.
                let scale = crate::font::adjusted_point_scale(8, sw);
                let tw = HudFrame::text_width(&text, scale);
                let (tx, ty) = (x + (w - tw) / 2.0, y + (h - 7.0 * scale) / 2.0);
                frame.text(tx + 1.0, ty + 1.0, scale, &text, [0.0, 0.0, 0.0, 1.0]);
                frame.text(
                    tx,
                    ty,
                    scale,
                    &text,
                    [254.0 / 255.0, 254.0 / 255.0, 254.0 / 255.0, 1.0],
                );
            }
        }
        // `W3DPowerDraw`: the scheme's `PowerWindow`, its `PowerBarUL`/`LR`
        // scaled to the display (`ControlBarScheme::init`). Without the
        // bar's frame a dark box stands in for the art under it, left out
        // with no power at all (a GLA player's bar shows nothing).
        if let Some(bar) = latest.power_bar.as_ref().filter(|_| bar_shown) {
            let (mut pos, size) = bar.window([screen_wh[0], screen_wh[1]]);
            // `PowerWindow` is a child of `ControlBarParent`.
            pos[1] += bar_dy;
            let [x, y, w, h] = [pos[0], pos[1], size[0], size[1]].map(|v| v as f32);
            if latest.power != (0, 0) && chrome.is_none() {
                frame.rect(x - 2.0, y - 2.0, w + 4.0, h + 4.0, [0.05, 0.06, 0.08, 0.8]);
                frame.rect(x, y, w, h, [0.0, 0.0, 0.0, 0.9]);
            }
            power::draw(&mut frame, bar, pos, size, latest.power);
            // The `PowerWindow` tooltip: `CONTROLBAR:Power` and its
            // description, formatted with the production and consumption.
            let c = self.cursor;
            // With the bar's chrome, the build tooltip layout shows it.
            let inside = c[0] >= x && c[0] < x + w && c[1] >= y - 2.0 && c[1] < y + h + 2.0;
            if inside && chrome.is_none() {
                let description = power::description(&power_format, latest.power);
                controlbar::draw_text_tip(
                    &mut frame,
                    [x, y + h + 6.0],
                    &power_name,
                    &description,
                    screen_wh[0],
                );
            }
        }
        // `commandButtonTooltip`: the hovered button's popup, else the
        // bar's own windows' (`ControlBar::init`'s), in the build tooltip
        // layout when the bar has one. The general's purchase window and
        // shortcut buttons lie over the bar, so theirs come first. The
        // layout is drawn after the general's windows, over them.
        let popup = chrome.as_deref().and_then(|c| c.help_popup.as_ref());
        let generals_tip = if bar_shown && popup.is_some() {
            self.generals_tooltip(latest.generals.as_ref(), chrome.as_deref())
        } else {
            None
        };
        let mut build_tip: Option<(Option<usize>, controlbar::Tooltip)> = None;
        if let Some(bar) = latest.bar.as_ref().filter(|_| bar_shown) {
            let button = match controlbar::hit(&self.layout, self.cursor) {
                Some(Hit::Button(i)) => bar
                    .buttons
                    .get(i)
                    .and_then(|b| self.tooltip(b))
                    .map(|tip| (i, tip)),
                _ => None,
            };
            let chrome_tip = || {
                let (c, p) = chrome.as_deref().zip(popup)?;
                hovering
                    .then(|| self.chrome_tooltip(c, p, latest.power, sw, sh))
                    .flatten()
            };
            // `showBuildTooltipLayout`'s wait, by the window's
            // `TOOLTIPDELAY` (the command buttons' 1, the money's and
            // power's 100, the others' -1).
            let delay = |name: &str, fallback: i32| {
                chrome
                    .as_deref()
                    .and_then(|c| c.tooltip_delay(name))
                    .unwrap_or(fallback)
            };
            let (under, tip) = match (generals_tip.clone(), button) {
                (Some((window, delay, tip)), _) => (Some((window, delay)), Some((None, tip))),
                (None, Some((i, tip))) => (
                    Some((
                        controlbar::TipWindow::Button(i),
                        delay(&format!("ButtonCommand{:02}", i + 1), 1),
                    )),
                    Some((Some(i), tip)),
                ),
                (None, None) => match popup.and(chrome_tip()) {
                    Some((name, tip)) => (
                        Some((controlbar::TipWindow::Chrome(name), delay(name, -1))),
                        Some((None, tip)),
                    ),
                    None => (None, None),
                },
            };
            let under = under.map(|(w, d)| (w, d, controlbar::is_push_button(w)));
            let replay = *lock(&self.shared.replay_playback);
            let dirty = Self::tooltip_ui_dirty(
                &mut self.tooltip_ui,
                self.ui_marks,
                &latest.selected,
                Some(bar),
                latest.generals.as_ref(),
            );
            let now = self.tooltip_clock.elapsed().as_millis() as u32;
            if self.tooltip_wait.frame(under, replay, dirty, now) {
                build_tip = tip;
            }
        } else {
            let dirty = Self::tooltip_ui_dirty(
                &mut self.tooltip_ui,
                self.ui_marks,
                &latest.selected,
                None,
                latest.generals.as_ref(),
            );
            let now = self.tooltip_clock.elapsed().as_millis() as u32;
            let replay = *lock(&self.shared.replay_playback);
            let under = generals_tip
                .as_ref()
                .map(|(w, d, _)| (*w, *d, controlbar::is_push_button(*w)));
            if self.tooltip_wait.frame(under, replay, dirty, now) {
                build_tip = generals_tip.map(|(_, _, tip)| (None, tip));
            }
        }
        if let Some(window) = chrome.as_deref().and_then(|c| c.diplomacy.as_ref()) {
            let multiplayer = !latest.diplomacy.is_empty();
            self.diplomacy.draw(
                &mut frame,
                window,
                &latest.diplomacy,
                multiplayer,
                screen_wh[0],
                screen_wh[1],
                self.cursor,
            );
        }
        if bar_shown {
            self.generals.pressed = match pushed {
                Some(HudPush::Generals(hit)) => Some(hit),
                _ => None,
            };
            self.generals.draw(
                &mut frame,
                latest.generals.as_ref(),
                screen_wh[0],
                screen_wh[1],
                self.cursor,
                chrome.as_deref(),
            );
        }
        match (build_tip, popup) {
            (Some((_, tip)), Some(p)) => p.draw(&mut frame, &tip, sw, sh, bar_dy as f32),
            (Some((Some(i), tip)), None) => {
                controlbar::draw_tooltip(&mut frame, &self.layout, i, &tip, screen_wh[0])
            }
            _ => {}
        }
        // Retail shows the hint and a button's mode with the cursor alone
        // (`InGameUI::updateCursor`), never as text beside it.
        let input = self.script_ui.input_enabled;
        // `Mouse::drawTooltip` for the moused-over object.
        if let Some(tip) = latest.tip.as_ref().filter(|t| Some(t.id) == moused_over) {
            if self.placement.is_none() && input {
                self.tip_timer.draw(
                    &mut frame,
                    &self.tip_style,
                    tip,
                    self.cursor,
                    [screen_wh[0], screen_wh[1]],
                    now_ms,
                );
            }
        }
        // `InGameUI::draw`'s military subtitle and named timers, the
        // popup, then the display's letterbox over them.
        self.script_ui.draw_text(
            &mut frame,
            screen_wh[0],
            screen_wh[1],
            latest.frame,
            &latest.counters,
        );
        // `drawFloatingText`.
        crate::world_text::draw_labels(&mut frame, &latest.floating, view_proj, screen_wh);
        // `postDraw`'s superweapon timers, unless a script hid them.
        if self.script_ui.show_superweapons() {
            crate::superweapons::draw(&mut frame, &latest.superweapons, screen_wh[0], screen_wh[1]);
        }
        self.script_ui
            .draw_popup(&mut frame, screen_wh[0], screen_wh[1]);
        self.script_ui
            .draw_letterbox(&mut frame, screen_wh[0], screen_wh[1]);
        // `TheTransitionHandler`: updated with the window manager, each
        // draw of a script's run, else 30 a second; drawn over the
        // windows.
        let per_draw = self.scripted();
        if let Some(h) = self.transitions.as_mut() {
            let steps = if per_draw {
                1
            } else {
                let now = Instant::now();
                let (at, owed) = self.transition_clock.unwrap_or((now, 0.0));
                let owed = owed + (now - at).as_secs_f32() * 30.0;
                let steps = owed.floor().min(4.0);
                self.transition_clock = Some((now, (owed - steps).min(1.0)));
                steps as usize
            };
            for _ in 0..steps {
                h.update();
            }
            h.draw_arrows(&mut frame);
        }
        let score_shown =
            (latest.outcome.is_some() || latest.exited) && lock(&self.shared.status).grace_done;
        if !score_shown {
            self.score_reveal = None;
        }
        if let (true, Some(screen)) = (score_shown, latest.score_screen.as_deref()) {
            let label = self.continue_label();
            // `ScoreScreenShow` moves a window manager update at a time:
            // each draw of a script's run, else 30 a second.
            let per_draw = self.scripted();
            let (f, clock) = self.score_reveal.get_or_insert((0, None));
            if per_draw {
                *f += 1;
            } else {
                let now = Instant::now();
                let (at, owed) = clock.unwrap_or((now, 1.0));
                let owed = owed + (now - at).as_secs_f32() * 30.0;
                let steps = owed.floor().min(4.0);
                *clock = Some((now, owed - steps));
                *f += steps as i32;
            }
            let reveal = *f;
            score::draw(
                &mut frame,
                screen,
                &latest.scores,
                &latest.advice,
                screen_wh[0],
                screen_wh[1],
                label.as_deref(),
                Some(reveal),
            );
        } else if let Some(outcome) = latest.outcome {
            endgame::draw(
                &mut frame,
                outcome,
                latest.end_screen.as_deref(),
                screen_wh[0],
                screen_wh[1],
                latest.frame / 30,
            );
        }
        // The quit menu, the options and their message boxes over it all.
        self.menus
            .draw(&mut frame, screen_wh[0], screen_wh[1], self.cursor);
        frame
    }
}

#[cfg(test)]
mod failover_message_tests {
    #[test]
    fn without_the_label_the_substitute_text_takes_the_frame() {
        assert_eq!(
            super::failover_message(None, 29129),
            "A pathfinding crash was prevented at frame 29129, now switching to the crash fixed pathfinding."
        );
    }
}
