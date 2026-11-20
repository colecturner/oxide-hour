// Based on EA's INIWater.cpp, Water.cpp and .h, and Snow.cpp and .h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `WaterSet`, `WaterTransparency` and `Weather` blocks.
use crate::color::{parse_rgb_color, parse_rgba_color_int, RgbColor, RgbaColorInt};
use crate::global_data::TIME_OF_DAY_NAMES;
use oxide_hour_formats::ini::{FieldParser, Ini, IniErrorKind, IniResult, LoadType, SEPS};

/// `WaterSetting`: one per time of day, all zero until read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WaterSetting {
    pub sky_texture_file: Vec<u8>,
    pub water_texture_file: Vec<u8>,
    pub vertex00_diffuse: RgbaColorInt,
    pub vertex10_diffuse: RgbaColorInt,
    pub vertex01_diffuse: RgbaColorInt,
    pub vertex11_diffuse: RgbaColorInt,
    pub water_diffuse_color: RgbaColorInt,
    pub transparent_water_diffuse: RgbaColorInt,
    pub u_scroll_per_ms: f32,
    pub v_scroll_per_ms: f32,
    pub sky_texels_per_unit: f32,
    pub water_repeat_count: i32,
}

/// `WaterTransparencySetting`.
#[derive(Debug, Clone, PartialEq)]
pub struct WaterTransparencySetting {
    pub transparent_water_depth: f32,
    pub min_water_opacity: f32,
    pub standing_water_color: RgbColor,
    pub standing_water_texture: Vec<u8>,
    pub additive_blend: bool,
    /// The constructor sets 140, 140 and 255 into these real components
    /// unscaled; colors read from INI are 0 to 1.
    pub radar_color: RgbColor,
    pub skybox_texture_n: Vec<u8>,
    pub skybox_texture_e: Vec<u8>,
    pub skybox_texture_s: Vec<u8>,
    pub skybox_texture_w: Vec<u8>,
    pub skybox_texture_t: Vec<u8>,
}

impl Default for WaterTransparencySetting {
    fn default() -> Self {
        Self {
            transparent_water_depth: 3.0,
            min_water_opacity: 1.0,
            standing_water_color: RgbColor {
                red: 1.0,
                green: 1.0,
                blue: 1.0,
            },
            standing_water_texture: b"TWWater01.tga".to_vec(),
            additive_blend: false,
            radar_color: RgbColor {
                red: 140.0,
                green: 140.0,
                blue: 255.0,
            },
            skybox_texture_n: b"TSMorningN.tga".to_vec(),
            skybox_texture_e: b"TSMorningE.tga".to_vec(),
            skybox_texture_s: b"TSMorningS.tga".to_vec(),
            skybox_texture_w: b"TSMorningW.tga".to_vec(),
            skybox_texture_t: b"TSMorningT.tga".to_vec(),
        }
    }
}

/// `WeatherSetting`.
#[derive(Debug, Clone, PartialEq)]
pub struct WeatherSetting {
    pub snow_texture: Vec<u8>,
    pub snow_frequency_scale_x: f32,
    pub snow_frequency_scale_y: f32,
    pub snow_amplitude: f32,
    pub snow_point_size: f32,
    pub snow_max_point_size: f32,
    pub snow_min_point_size: f32,
    pub snow_quad_size: f32,
    pub snow_box_dimensions: f32,
    pub snow_box_density: f32,
    pub snow_velocity: f32,
    pub use_point_sprites: bool,
    pub snow_enabled: bool,
}

impl Default for WeatherSetting {
    fn default() -> Self {
        Self {
            snow_texture: b"EXSnowFlake.tga".to_vec(),
            snow_frequency_scale_x: 0.0533,
            snow_frequency_scale_y: 0.0275,
            snow_amplitude: 5.0,
            snow_point_size: 1.0,
            snow_max_point_size: 64.0,
            snow_min_point_size: 0.0,
            snow_quad_size: 0.5,
            snow_box_dimensions: 200.0,
            snow_box_density: 1.0,
            snow_velocity: 4.0,
            use_point_sprites: true,
            snow_enabled: false,
        }
    }
}

/// `WaterSettings`, `TheWaterTransparency` and `TheWeatherSetting`: the
/// latter two exist once their first block is read. A map.ini
/// `INI_LOAD_CREATE_OVERRIDES` block copies the master setting (not the
/// previous override) and links the copy after the final override
/// (`reference/ea-INIWater.cpp:89-109`, `reference/ea-Snow.cpp:126-146`), so
/// the `*_base` fields keep the master while the plain fields are the
/// effective final override.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Water {
    pub settings: [WaterSetting; TIME_OF_DAY_NAMES.len()],
    pub transparency: Option<WaterTransparencySetting>,
    pub transparency_base: Option<WaterTransparencySetting>,
    pub weather: Option<WeatherSetting>,
    pub weather_base: Option<WeatherSetting>,
}

macro_rules! fields {
    ($ty:ty, $(($name:literal, $field:ident, $parse:expr)),* $(,)?) => {
        &[$(($name, {
            fn parse(ini: &mut Ini<'_>, target: &mut $ty) -> IniResult<()> {
                target.$field = $parse(ini)?;
                Ok(())
            }
            parse
        })),*]
    };
}

fn real(ini: &mut Ini<'_>) -> IniResult<f32> {
    ini.parse_real()
}

fn int(ini: &mut Ini<'_>) -> IniResult<i32> {
    ini.parse_int()
}

fn boolean(ini: &mut Ini<'_>) -> IniResult<bool> {
    ini.parse_bool()
}

fn ascii(ini: &mut Ini<'_>) -> IniResult<Vec<u8>> {
    Ok(ini.ascii_string())
}

/// `INI::parseWaterSettingDefinition`: `WaterSet <time of day>`, matched
/// without case against the names from `NONE` (which is accepted) on; an
/// unknown name is invalid. Every load type reads into the same setting.
pub fn parse_water_setting(ini: &mut Ini<'_>, water: &mut Water) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let Some(index) = TIME_OF_DAY_NAMES
        .iter()
        .position(|n| n.as_bytes().eq_ignore_ascii_case(&name))
    else {
        let detail = format!("time of day {}", String::from_utf8_lossy(&name));
        return Err(ini.error(IniErrorKind::InvalidData, detail));
    };
    let fields: &[(&[u8], FieldParser<WaterSetting>)] = fields!(
        WaterSetting,
        (b"SkyTexture", sky_texture_file, ascii),
        (b"WaterTexture", water_texture_file, ascii),
        (b"Vertex00Color", vertex00_diffuse, parse_rgba_color_int),
        (b"Vertex10Color", vertex10_diffuse, parse_rgba_color_int),
        (b"Vertex01Color", vertex01_diffuse, parse_rgba_color_int),
        (b"Vertex11Color", vertex11_diffuse, parse_rgba_color_int),
        (b"DiffuseColor", water_diffuse_color, parse_rgba_color_int),
        (
            b"TransparentDiffuseColor",
            transparent_water_diffuse,
            parse_rgba_color_int
        ),
        (b"UScrollPerMS", u_scroll_per_ms, real),
        (b"VScrollPerMS", v_scroll_per_ms, real),
        (b"SkyTexelsPerUnit", sky_texels_per_unit, real),
        (b"WaterRepeatCount", water_repeat_count, int),
    );
    ini.init_from_ini(&mut water.settings[index], fields)
}

/// The first block of a setting creates it (and becomes the master); a
/// later block is invalid unless it creates overrides, which copy the master
/// setting and become the new final override. The bool is true when this
/// block created the master, which the caller then fills in after parsing.
fn first_or_override<'a, T: Clone + Default>(
    ini: &Ini<'_>,
    setting: &'a mut Option<T>,
    base: &'a mut Option<T>,
    what: &str,
) -> IniResult<(&'a mut T, bool)> {
    match ini.load_type() {
        LoadType::CreateOverrides => {
            let created = base.is_none();
            let copy = base.get_or_insert_with(T::default).clone();
            Ok((setting.insert(copy), created))
        }
        _ => {
            if setting.is_some() {
                return Err(ini.error(IniErrorKind::InvalidData, format!("a second {what}")));
            }
            *base = Some(T::default());
            Ok((setting.insert(T::default()), true))
        }
    }
}

/// `INI::parseWaterTransparencyDefinition`.
pub fn parse_water_transparency(ini: &mut Ini<'_>, water: &mut Water) -> IniResult<()> {
    let (setting, created) = first_or_override(
        ini,
        &mut water.transparency,
        &mut water.transparency_base,
        "WaterTransparency",
    )?;
    let fields: &[(&[u8], FieldParser<WaterTransparencySetting>)] = fields!(
        WaterTransparencySetting,
        (b"TransparentWaterDepth", transparent_water_depth, real),
        (b"TransparentWaterMinOpacity", min_water_opacity, real),
        (b"StandingWaterColor", standing_water_color, parse_rgb_color),
        (b"StandingWaterTexture", standing_water_texture, ascii),
        (b"AdditiveBlending", additive_blend, boolean),
        (b"RadarWaterColor", radar_color, parse_rgb_color),
        (b"SkyboxTextureN", skybox_texture_n, ascii),
        (b"SkyboxTextureE", skybox_texture_e, ascii),
        (b"SkyboxTextureS", skybox_texture_s, ascii),
        (b"SkyboxTextureW", skybox_texture_w, ascii),
        (b"SkyboxTextureT", skybox_texture_t, ascii),
    );
    ini.init_from_ini(setting, fields)?;
    if created {
        water.transparency_base = water.transparency.clone();
    }
    Ok(())
}

/// `INI::parseWeatherDefinition`.
pub fn parse_weather(ini: &mut Ini<'_>, water: &mut Water) -> IniResult<()> {
    let (setting, created) =
        first_or_override(ini, &mut water.weather, &mut water.weather_base, "Weather")?;
    let fields: &[(&[u8], FieldParser<WeatherSetting>)] = fields!(
        WeatherSetting,
        (b"SnowTexture", snow_texture, ascii),
        (b"SnowFrequencyScaleX", snow_frequency_scale_x, real),
        (b"SnowFrequencyScaleY", snow_frequency_scale_y, real),
        (b"SnowAmplitude", snow_amplitude, real),
        (b"SnowPointSize", snow_point_size, real),
        (b"SnowMaxPointSize", snow_max_point_size, real),
        (b"SnowMinPointSize", snow_min_point_size, real),
        (b"SnowQuadSize", snow_quad_size, real),
        (b"SnowBoxDimensions", snow_box_dimensions, real),
        (b"SnowBoxDensity", snow_box_density, real),
        (b"SnowVelocity", snow_velocity, real),
        (b"SnowPointSprites", use_point_sprites, boolean),
        (b"SnowEnabled", snow_enabled, boolean),
    );
    ini.init_from_ini(setting, fields)?;
    if created {
        water.weather_base = water.weather.clone();
    }
    Ok(())
}
