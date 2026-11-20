//! Helpers shared by the INI block tests.
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{IniErrorKind, LoadType};

/// Loads `text` as one INI file, reporting an error's kind and line.
pub fn load(data: &mut GameData, text: &str) -> Result<(), (IniErrorKind, u32)> {
    data.load_ini(text.as_bytes(), LoadType::Overwrite, None)
        .map_err(|error| (error.kind, error.line))
}
