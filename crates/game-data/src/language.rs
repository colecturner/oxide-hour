// Based on EA's GlobalLanguage.cpp and .h, INIVideo.cpp and VideoPlayer.cpp
// and .h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Language` and `Video` blocks.
use iron_dunes_formats::ini::{scan_bool, scan_int, FieldParser, Ini, IniResult, SEPS};

/// `FontDesc`.
#[derive(Debug, Clone, PartialEq)]
pub struct FontDesc {
    pub name: Vec<u8>,
    pub size: i32,
    pub bold: bool,
}

impl Default for FontDesc {
    fn default() -> Self {
        FontDesc {
            name: b"Arial Unicode MS".to_vec(),
            size: 12,
            bold: false,
        }
    }
}

/// `GlobalLanguage`.
#[derive(Debug, Clone, PartialEq)]
pub struct GlobalLanguage {
    pub unicode_font_name: Vec<u8>,
    /// `LocalFontFile`s, each put first.
    pub local_fonts: Vec<Vec<u8>>,
    pub military_caption_speed: i32,
    pub use_hard_wrap: bool,
    pub resolution_font_size_adjustment: f32,
    pub military_caption_delay_ms: i32,
    pub copyright_font: FontDesc,
    pub message_font: FontDesc,
    pub military_caption_title_font: FontDesc,
    pub military_caption_font: FontDesc,
    pub superweapon_countdown_normal_font: FontDesc,
    pub superweapon_countdown_ready_font: FontDesc,
    pub named_timer_countdown_normal_font: FontDesc,
    pub named_timer_countdown_ready_font: FontDesc,
    pub drawable_caption_font: FontDesc,
    pub default_window_font: FontDesc,
    pub default_display_string_font: FontDesc,
    pub tooltip_font_name: FontDesc,
    pub native_debug_display: FontDesc,
    pub draw_group_info_font: FontDesc,
    pub credits_title_font: FontDesc,
    pub credits_position_font: FontDesc,
    pub credits_normal_font: FontDesc,
}

impl Default for GlobalLanguage {
    fn default() -> Self {
        GlobalLanguage {
            unicode_font_name: Vec::new(),
            local_fonts: Vec::new(),
            military_caption_speed: 0,
            use_hard_wrap: false,
            resolution_font_size_adjustment: 0.7,
            military_caption_delay_ms: 750,
            copyright_font: FontDesc::default(),
            message_font: FontDesc::default(),
            military_caption_title_font: FontDesc::default(),
            military_caption_font: FontDesc::default(),
            superweapon_countdown_normal_font: FontDesc::default(),
            superweapon_countdown_ready_font: FontDesc::default(),
            named_timer_countdown_normal_font: FontDesc::default(),
            named_timer_countdown_ready_font: FontDesc::default(),
            drawable_caption_font: FontDesc::default(),
            default_window_font: FontDesc::default(),
            default_display_string_font: FontDesc::default(),
            tooltip_font_name: FontDesc::default(),
            native_debug_display: FontDesc::default(),
            draw_group_info_font: FontDesc::default(),
            credits_title_font: FontDesc::default(),
            credits_position_font: FontDesc::default(),
            credits_normal_font: FontDesc::default(),
        }
    }
}

impl GlobalLanguage {
    /// `GlobalLanguage::adjustFontSize`: scaled by the horizontal
    /// resolution over 800, damped by the adjustment and clamped to 1 to 2,
    /// then floored.
    pub fn adjust_font_size(&self, font_size: i32, x_resolution: i32) -> i32 {
        let factor = x_resolution as f32 / 800.0;
        let factor = (1.0 + (factor - 1.0) * self.resolution_font_size_adjustment).clamp(1.0, 2.0);
        (font_size as f32 * factor).floor() as i32
    }
}

/// `GlobalLanguage::init`'s file: `Data\<language>\Language.ini`. The
/// `Language9x.ini` beside it is only used on Windows 9x.
pub fn language_file_name(language: &str) -> Vec<u8> {
    format!("Data\\{language}\\Language.ini").into_bytes()
}

macro_rules! fields {
    ($(($name:literal, $field:ident, $parse:expr)),* $(,)?) => {
        &[$(($name, {
            fn parse(ini: &mut Ini<'_>, target: &mut GlobalLanguage) -> IniResult<()> {
                target.$field = $parse(ini)?;
                Ok(())
            }
            parse
        })),*]
    };
}

/// `GlobalLanguage::parseFontDesc`: a quoted name, a size and a bold flag.
fn font(ini: &mut Ini<'_>) -> IniResult<FontDesc> {
    let name = ini.quoted_ascii_string()?;
    let size = ini.scan_token(scan_int, SEPS)?;
    let bold = ini.scan_token(scan_bool, SEPS)?;
    Ok(FontDesc { name, size, bold })
}

fn ascii(ini: &mut Ini<'_>) -> IniResult<Vec<u8>> {
    Ok(ini.ascii_string())
}

fn int(ini: &mut Ini<'_>) -> IniResult<i32> {
    ini.parse_int()
}

fn boolean(ini: &mut Ini<'_>) -> IniResult<bool> {
    ini.parse_bool()
}

fn real(ini: &mut Ini<'_>) -> IniResult<f32> {
    ini.parse_real()
}

/// `GlobalLanguage::parseFontFileName`.
fn local_font_file(ini: &mut Ini<'_>, language: &mut GlobalLanguage) -> IniResult<()> {
    let name = ini.ascii_string();
    language.local_fonts.insert(0, name);
    Ok(())
}

/// `INI::parseLanguageDefinition`: `Language`, without a name, over the
/// one `GlobalLanguage`.
pub fn parse_language_definition(
    ini: &mut Ini<'_>,
    language: &mut GlobalLanguage,
) -> IniResult<()> {
    let table: &[(&[u8], FieldParser<GlobalLanguage>)] = fields!(
        (b"UnicodeFontName", unicode_font_name, ascii),
        (b"MilitaryCaptionSpeed", military_caption_speed, int),
        (b"UseHardWordWrap", use_hard_wrap, boolean),
        (
            b"ResolutionFontAdjustment",
            resolution_font_size_adjustment,
            real
        ),
        (b"CopyrightFont", copyright_font, font),
        (b"MessageFont", message_font, font),
        (
            b"MilitaryCaptionTitleFont",
            military_caption_title_font,
            font
        ),
        (b"MilitaryCaptionDelayMS", military_caption_delay_ms, int),
        (b"MilitaryCaptionFont", military_caption_font, font),
        (
            b"SuperweaponCountdownNormalFont",
            superweapon_countdown_normal_font,
            font
        ),
        (
            b"SuperweaponCountdownReadyFont",
            superweapon_countdown_ready_font,
            font
        ),
        (
            b"NamedTimerCountdownNormalFont",
            named_timer_countdown_normal_font,
            font
        ),
        (
            b"NamedTimerCountdownReadyFont",
            named_timer_countdown_ready_font,
            font
        ),
        (b"DrawableCaptionFont", drawable_caption_font, font),
        (b"DefaultWindowFont", default_window_font, font),
        (
            b"DefaultDisplayStringFont",
            default_display_string_font,
            font
        ),
        (b"TooltipFontName", tooltip_font_name, font),
        (b"NativeDebugDisplay", native_debug_display, font),
        (b"DrawGroupInfoFont", draw_group_info_font, font),
        (b"CreditsTitleFont", credits_title_font, font),
        (b"CreditsMinorTitleFont", credits_position_font, font),
        (b"CreditsNormalFont", credits_normal_font, font),
    );
    let mut fields = table.to_vec();
    fields.push((b"LocalFontFile", local_font_file));
    ini.init_from_ini(language, &fields)
}

/// `Video`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Video {
    pub filename: Vec<u8>,
    pub internal_name: Vec<u8>,
    pub comment_for_wb: Vec<u8>,
}

fn filename(ini: &mut Ini<'_>, video: &mut Video) -> IniResult<()> {
    video.filename = ini.ascii_string();
    Ok(())
}

fn comment(ini: &mut Ini<'_>, video: &mut Video) -> IniResult<()> {
    video.comment_for_wb = ini.ascii_string();
    Ok(())
}

/// `INI::parseVideoDefinition`: `Video <name>` read into a new video,
/// which `VideoPlayer::addVideo` puts in place of the one with the same
/// name (exactly), else last.
pub fn parse_video_definition(ini: &mut Ini<'_>, videos: &mut Vec<Video>) -> IniResult<()> {
    let mut video = Video {
        internal_name: ini.token(SEPS)?.to_vec(),
        ..Video::default()
    };
    let fields: &[(&[u8], FieldParser<Video>)] = &[(b"Filename", filename), (b"Comment", comment)];
    ini.init_from_ini(&mut video, fields)?;
    match videos
        .iter_mut()
        .find(|v| v.internal_name == video.internal_name)
    {
        Some(existing) => *existing = video,
        None => videos.push(video),
    }
    Ok(())
}

/// `HeaderTemplate`. Its game font is not ported.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HeaderTemplate {
    pub name: Vec<u8>,
    pub font_name: Vec<u8>,
    pub point: i32,
    pub bold: bool,
}

/// `HeaderTemplateManager::init`'s file: `Data\<language>\HeaderTemplate.ini`.
/// The `HeaderTemplate9x.ini` beside it is only used on Windows 9x.
pub fn header_template_file_name(language: &str) -> Vec<u8> {
    format!("Data\\{language}\\HeaderTemplate.ini").into_bytes()
}

/// `HeaderTemplateManager::findHeaderTemplate`: by the exact name. New
/// templates go first in the list, so this finds the latest.
pub fn find_header_template<'a>(
    templates: &'a [HeaderTemplate],
    name: &[u8],
) -> Option<&'a HeaderTemplate> {
    templates.iter().find(|t| t.name == name)
}

fn header_font(ini: &mut Ini<'_>, header: &mut HeaderTemplate) -> IniResult<()> {
    header.font_name = ini.quoted_ascii_string()?;
    Ok(())
}

fn header_point(ini: &mut Ini<'_>, header: &mut HeaderTemplate) -> IniResult<()> {
    header.point = ini.parse_int()?;
    Ok(())
}

fn header_bold(ini: &mut Ini<'_>, header: &mut HeaderTemplate) -> IniResult<()> {
    header.bold = ini.parse_bool()?;
    Ok(())
}

/// `INI::parseHeaderTemplateDefinition`: `HeaderTemplate <name>`. A name
/// already defined (exactly) is read again into that template, which only
/// debug builds of the original stop on; a new one goes first.
pub fn parse_header_template_definition(
    ini: &mut Ini<'_>,
    templates: &mut Vec<HeaderTemplate>,
) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let index = match templates.iter().position(|t| t.name == name) {
        Some(index) => index,
        None => {
            templates.insert(
                0,
                HeaderTemplate {
                    name,
                    ..HeaderTemplate::default()
                },
            );
            0
        }
    };
    let fields: &[(&[u8], FieldParser<HeaderTemplate>)] = &[
        (b"Font", header_font),
        (b"Point", header_point),
        (b"Bold", header_bold),
    ];
    ini.init_from_ini(&mut templates[index], fields)
}
