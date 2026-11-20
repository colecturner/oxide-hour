// Based on EA's Credits.cpp and .h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The `Credits` block.
use crate::color::{make_color, parse_color_int, Color};
use crate::fields::parse_lookup_list;
use crate::game_text::GameText;
use oxide_hour_formats::ini::{FieldParser, Ini, IniErrorKind, IniResult};

/// `CREDIT_STYLE_TITLE`.
pub const CREDIT_STYLE_TITLE: i32 = 0;
/// `CREDIT_STYLE_POSITION`.
pub const CREDIT_STYLE_POSITION: i32 = 1;
/// `CREDIT_STYLE_NORMAL`.
pub const CREDIT_STYLE_NORMAL: i32 = 2;
/// `CREDIT_STYLE_COLUMN`.
pub const CREDIT_STYLE_COLUMN: i32 = 3;
/// `CREDIT_STYLE_BLANK`.
pub const CREDIT_STYLE_BLANK: i32 = 4;

/// `CreditStyleNames`.
pub const CREDIT_STYLE_NAMES: [(&str, i32); 4] = [
    ("TITLE", CREDIT_STYLE_TITLE),
    ("MINORTITLE", CREDIT_STYLE_POSITION),
    ("NORMAL", CREDIT_STYLE_NORMAL),
    ("COLUMN", CREDIT_STYLE_COLUMN),
];

/// `CreditsLine`, keeping the text as read; [`credit_text`] turns it into
/// what is shown.
#[derive(Debug, Clone, PartialEq)]
pub struct CreditsLine {
    pub style: i32,
    pub text: Vec<u8>,
    pub second_text: Vec<u8>,
    pub use_second: bool,
    pub done: bool,
}

impl CreditsLine {
    fn new(style: i32, text: Vec<u8>) -> Self {
        CreditsLine {
            style,
            text,
            second_text: Vec::new(),
            use_second: false,
            done: false,
        }
    }
}

/// `CreditsManager::getUnicodeString`: `<BLANK>` is empty, text with a
/// `:` is fetched from the game text, and other text is widened.
pub fn credit_text(text: &[u8], game_text: &GameText) -> Vec<u16> {
    if text == b"<BLANK>" {
        Vec::new()
    } else if text.contains(&b':') {
        game_text.fetch(text).0
    } else {
        text.iter().map(|&c| u16::from(c)).collect()
    }
}

/// The INI fields of `CreditsManager`, with its lines.
#[derive(Debug, Clone, PartialEq)]
pub struct Credits {
    pub scroll_rate: i32,
    pub scroll_rate_per_frames: i32,
    pub scroll_down: bool,
    pub title_color: Color,
    pub position_color: Color,
    pub normal_color: Color,
    pub current_style: i32,
    pub lines: Vec<CreditsLine>,
}

impl Default for Credits {
    fn default() -> Self {
        let white = make_color(255, 255, 255, 255);
        Credits {
            scroll_rate: 1,
            scroll_rate_per_frames: 1,
            scroll_down: true,
            title_color: white,
            position_color: white,
            normal_color: white,
            current_style: CREDIT_STYLE_NORMAL,
            lines: Vec::new(),
        }
    }
}

impl Credits {
    /// The end of `CreditsManager::load`: rates below 1 become 1. The
    /// font height it then measures is not ported.
    pub fn finish_load(&mut self) {
        if self.scroll_rate_per_frames <= 0 {
            self.scroll_rate_per_frames = 1;
        }
        if self.scroll_rate <= 0 {
            self.scroll_rate = 1;
        }
    }
}

macro_rules! fields {
    ($(($name:literal, $field:ident, $parse:expr)),* $(,)?) => {
        &[$(($name, {
            fn parse(ini: &mut Ini<'_>, target: &mut Credits) -> IniResult<()> {
                target.$field = $parse(ini)?;
                Ok(())
            }
            parse
        })),*]
    };
}

fn int(ini: &mut Ini<'_>) -> IniResult<i32> {
    ini.parse_int()
}

fn boolean(ini: &mut Ini<'_>) -> IniResult<bool> {
    ini.parse_bool()
}

fn style(ini: &mut Ini<'_>) -> IniResult<i32> {
    parse_lookup_list(ini, &CREDIT_STYLE_NAMES)
}

/// `CreditsManager::parseBlank`.
fn blank(_: &mut Ini<'_>, credits: &mut Credits) -> IniResult<()> {
    credits
        .lines
        .push(CreditsLine::new(CREDIT_STYLE_BLANK, Vec::new()));
    Ok(())
}

/// `CreditsManager::parseText` and `addText`: a quoted string in the
/// current style. In the column style it fills the second column of the
/// last line when that is a column line still open, else starts one. A
/// column with no line before it reads the original's empty list, and is
/// invalid data here.
fn text(ini: &mut Ini<'_>, credits: &mut Credits) -> IniResult<()> {
    let text = ini.quoted_ascii_string()?;
    match credits.current_style {
        CREDIT_STYLE_COLUMN => {
            let Some(last) = credits.lines.last_mut() else {
                return Err(ini.error(IniErrorKind::InvalidData, "a column with no line before it"));
            };
            if last.style != CREDIT_STYLE_COLUMN || last.done {
                let mut line = CreditsLine::new(CREDIT_STYLE_COLUMN, text);
                line.use_second = true;
                credits.lines.push(line);
            } else {
                last.second_text = text;
                last.done = true;
            }
        }
        style => credits.lines.push(CreditsLine::new(style, text)),
    }
    Ok(())
}

/// `INI::parseCredits`: `Credits`, without a name.
pub fn parse_credits(ini: &mut Ini<'_>, credits: &mut Credits) -> IniResult<()> {
    let table: &[(&[u8], FieldParser<Credits>)] = fields!(
        (b"ScrollRate", scroll_rate, int),
        (b"ScrollRateEveryFrames", scroll_rate_per_frames, int),
        (b"ScrollDown", scroll_down, boolean),
        (b"TitleColor", title_color, parse_color_int),
        (b"MinorTitleColor", position_color, parse_color_int),
        (b"NormalColor", normal_color, parse_color_int),
        (b"Style", current_style, style),
    );
    let mut fields = table.to_vec();
    fields.extend([
        (&b"Blank"[..], blank as FieldParser<Credits>),
        (b"Text", text),
    ]);
    ini.init_from_ini(credits, &fields)
}
