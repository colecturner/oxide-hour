// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The map's weather (`SnowManager`, `W3DSnowManager`): snow, or rain with
//! a rain drop texture, falling in a box around the camera.
//!
//! The settings are `Weather.ini`'s, then the `Weather` block of the map's
//! `map.ini` (`INI::parseWeatherDefinition` with
//! `INI_LOAD_CREATE_OVERRIDES`). `SnowEnabled` turns it on; twelve stock
//! maps do (Lights Out, Bitter Winter and Flooded Plains among them).
//!
//! `updateIniSettings` fills a 64 by 64 table of starting heights with
//! `rand() % SnowBoxDimensions`. Each emitter, one every
//! `1 / SnowBoxDensity` world units on a grid around the camera, takes
//! its table entry by its grid position, falls `SnowVelocity` units a
//! second from the box's ceiling (the camera's height plus half the box),
//! wrapping at the box's floor, and sways by `SnowAmplitude` sines of its
//! height. `W3DSnowManager::render` draws them as point sprites
//! (`D3DRS_POINTSCALE_C` 1: `SnowPointSize` times the viewport's height
//! over the eye distance, in pixels, held to `SnowMinPointSize` and
//! `SnowMaxPointSize`) with the alpha shader, white and unlit.
//!
//! Departures, as retail's draws are not reproducible: the table's
//! `rand()` is the MSVC generator from its default seed of 1, drawn for
//! `GameClient::init`'s `Weather.ini` settings and again for the map's;
//! retail's position in that shared sequence depends on every earlier
//! `rand()` caller. The clock (`WW3D::Get_Frame_Time` summed) is the
//! logic frame's sync time, 33 ms a frame, as the clouds' is. The point
//! sprites are drawn as camera-facing squares of the size the point scale
//! gives, among the translucent particles instead of before them.

use crate::particles::{Shader, Sprite, WHOLE_TEXTURE};
use oxide_hour_data::water::WeatherSetting;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_formats::vfs::FileSystem;

const NOISE_X: usize = 64;
const NOISE_Y: usize = 64;
/// `MAXIMUM_CAMERA_DISTANCE`: added to a grid position before the table
/// lookup so that it is positive.
const MAXIMUM_CAMERA_DISTANCE: i32 = 100_000;

/// The MSVC runtime's `rand()`: `seed * 214013 + 2531011`, bits 16-30.
struct MsvcRand(u32);

impl MsvcRand {
    fn next(&mut self) -> i32 {
        self.0 = self.0.wrapping_mul(214_013).wrapping_add(2_531_011);
        ((self.0 >> 16) & 0x7fff) as i32
    }
}

/// `Weather.ini` and then the map's own `Weather` block, if any.
/// `real_map` is the map file's resolved path (`Maps\X\X.map`).
pub fn load_settings(
    fs: &mut FileSystem,
    real_map: Option<&[u8]>,
) -> (WeatherSetting, WeatherSetting) {
    let mut data = oxide_hour_data::GameData::default();
    for name in [
        &b"Data\\INI\\Default\\Weather.ini"[..],
        b"Data\\INI\\Weather.ini",
    ] {
        let mut bytes = Vec::new();
        if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
            let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
        }
    }
    let base = data
        .water
        .weather
        .clone()
        .or_else(|| data.water.weather_base.clone())
        .unwrap_or_default();
    if let Some(map) = real_map {
        let dir = map
            .iter()
            .rposition(|&b| b == b'\\' || b == b'/')
            .map_or(&map[..0], |i| &map[..i]);
        let mut path = dir.to_vec();
        path.extend_from_slice(b"\\map.ini");
        let mut bytes = Vec::new();
        if matches!(fs.copy(&path, &mut bytes), Ok(Some(_))) {
            // Only the weather blocks: the rest of map.ini (object
            // overrides and the like) is the logic's.
            for block in weather_blocks(&bytes) {
                let _ = data.load_ini(&block, LoadType::CreateOverrides, None);
            }
        }
    }
    let map = data
        .water
        .weather
        .clone()
        .or(data.water.weather_base.clone())
        .unwrap_or_default();
    (base, map)
}

/// Each `Weather` ... `End` block of an INI file, as its own text.
fn weather_blocks(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut blocks = Vec::new();
    let mut current: Option<Vec<u8>> = None;
    for line in bytes.split(|&b| b == b'\n') {
        let code = line.split(|&b| b == b';').next().unwrap_or(&[]);
        let first = code
            .split(|b: &u8| b.is_ascii_whitespace() || *b == b'=')
            .find(|t| !t.is_empty());
        match (&mut current, first) {
            (None, Some(t)) if t.eq_ignore_ascii_case(b"Weather") => {
                let mut block = line.to_vec();
                block.push(b'\n');
                current = Some(block);
            }
            (Some(block), t) => {
                block.extend_from_slice(line);
                block.push(b'\n');
                if t.is_some_and(|t| t.eq_ignore_ascii_case(b"End")) {
                    blocks.extend(current.take());
                }
            }
            _ => {}
        }
    }
    blocks
}

/// `W3DSnowManager` for one map.
pub struct Snow {
    setting: WeatherSetting,
    starting_heights: Vec<f32>,
    emitter_spacing: f32,
    full_time_period: f32,
    /// The flake texture (`SnowTexture`).
    pub texture: Option<u32>,
}

impl Snow {
    /// `SnowManager::init` with the game's settings, then
    /// `updateIniSettings` with the map's; `None` when the map has no
    /// weather.
    pub fn new(base: &WeatherSetting, map: &WeatherSetting) -> Option<Self> {
        if !map.snow_enabled {
            return None;
        }
        let mut rand = MsvcRand(1);
        let mut heights = Vec::new();
        for setting in [base, map] {
            let dims = setting.snow_box_dimensions as i32;
            heights = (0..NOISE_X * NOISE_Y)
                .map(|_| {
                    if dims > 0 {
                        (rand.next() % dims) as f32
                    } else {
                        0.0
                    }
                })
                .collect();
        }
        Some(Self {
            setting: map.clone(),
            starting_heights: heights,
            emitter_spacing: 1.0 / map.snow_box_density,
            full_time_period: map.snow_box_dimensions / map.snow_velocity,
            texture: None,
        })
    }

    pub fn texture_name(&self) -> &[u8] {
        &self.setting.snow_texture
    }

    /// The flakes of logic frame `frame` seen from `eye`: each a white
    /// alpha sprite of its point sprite's size, for a viewport `rows`
    /// pixels high whose half height has tangent `tan_y`.
    pub fn flakes(&self, frame: u32, eye: [f32; 3], rows: f32, tan_y: f32, out: &mut Vec<Sprite>) {
        let s = &self.setting;
        let spacing = self.emitter_spacing;
        if spacing.is_nan()
            || spacing <= 0.0
            || self.full_time_period.is_nan()
            || self.full_time_period <= 0.0
            || s.snow_box_dimensions <= 0.0
        {
            return;
        }
        // `update`: the time, wrapped at the full period.
        let time = (f64::from(frame) * 33.0 / 1000.0) as f32 % self.full_time_period;
        let half = (s.snow_box_dimensions / spacing * 0.5).floor() as i32;
        let centre_x = (eye[0] / spacing).floor() as i32;
        let centre_y = (eye[1] / spacing).floor() as i32;
        let ceiling = eye[2] + s.snow_box_dimensions / 2.0;
        let camera_offset = eye[2] % s.snow_box_dimensions;
        let travelled = time * s.snow_velocity + camera_offset;
        for y in centre_y - half..centre_y + half {
            for x in centre_x - half..centre_x + half {
                let noise = ((x + MAXIMUM_CAMERA_DISTANCE) & (NOISE_X as i32 - 1))
                    + ((y + MAXIMUM_CAMERA_DISTANCE) & (NOISE_Y as i32 - 1)) * NOISE_X as i32;
                let start = self.starting_heights[noise as usize];
                let h0 = ceiling - (travelled + start) % s.snow_box_dimensions;
                let pos = [
                    x as f32 * spacing
                        + s.snow_amplitude * (h0 * s.snow_frequency_scale_x + x as f32).sin(),
                    y as f32 * spacing
                        + s.snow_amplitude * (h0 * s.snow_frequency_scale_y + y as f32).sin(),
                    h0,
                ];
                let d = ((pos[0] - eye[0]).powi(2)
                    + (pos[1] - eye[1]).powi(2)
                    + (pos[2] - eye[2]).powi(2))
                .sqrt();
                if d <= 0.0 {
                    continue;
                }
                let pixels = (rows * s.snow_point_size / d)
                    .max(s.snow_min_point_size)
                    .min(s.snow_max_point_size);
                out.push(Sprite {
                    pos,
                    size: pixels * 2.0 * d * tan_y / rows,
                    colour: [1.0; 4],
                    angle: 0.0,
                    ground_aligned: false,
                    texture: self.texture,
                    shader: Shader::Alpha,
                    uv: WHOLE_TEXTURE,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msvc_rand_from_its_default_seed() {
        let mut r = MsvcRand(1);
        assert_eq!([r.next(), r.next(), r.next()], [41, 18467, 6334]);
    }

    #[test]
    fn only_the_weather_block_of_a_map_ini_is_taken() {
        let ini = b"Object Foo\r\n  Bar = 1\r\nEnd\r\n; Weather\r\nWeather\r\n SnowEnabled = yes ; on\r\n SnowVelocity = 3.0\r\nEnd\r\nWater\r\nEnd\r\n";
        let blocks = weather_blocks(ini);
        assert_eq!(blocks.len(), 1);
        assert!(blocks[0].starts_with(b"Weather"));
        assert!(blocks[0].ends_with(b"End\r\n"));
        let mut data = oxide_hour_data::GameData::default();
        data.load_ini(
            b"Weather\r\n SnowVelocity = 4.0\r\nEnd\r\n",
            LoadType::Overwrite,
            None,
        )
        .unwrap();
        data.load_ini(&blocks[0], LoadType::CreateOverrides, None)
            .unwrap();
        let w = data.water.weather.unwrap();
        assert!(w.snow_enabled);
        assert_eq!(w.snow_velocity, 3.0);
    }

    /// The flakes fill the box around the camera, one an emitter, inside
    /// its ceiling and floor, and an unclamped point sprite's world size
    /// is the same at every distance (`2 * SnowPointSize * tan_y`).
    #[test]
    fn flakes_fill_the_box_around_the_camera() {
        let setting = WeatherSetting {
            snow_enabled: true,
            snow_box_dimensions: 100.0,
            snow_point_size: 0.16,
            snow_max_point_size: 1000.0,
            ..WeatherSetting::default()
        };
        let snow = Snow::new(&WeatherSetting::default(), &setting).unwrap();
        let mut out = Vec::new();
        let eye = [500.0, 600.0, 300.0];
        snow.flakes(90, eye, 614.0, 0.28, &mut out);
        assert_eq!(out.len(), 100 * 100);
        for f in &out {
            assert!(f.pos[2] <= 350.0 && f.pos[2] > 250.0);
            assert!((f.size - 2.0 * 0.16 * 0.28).abs() < 1e-4);
        }
        assert!(Snow::new(&WeatherSetting::default(), &WeatherSetting::default()).is_none());
    }
}
