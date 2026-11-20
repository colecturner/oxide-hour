//! Reading the port's own environment settings.
//!
//! The project was called Iron Dunes up to 1.0.0, and its settings were
//! `OXIDE_HOUR_*`. They are now `OXIDE_HOUR_*`. [`var_os`] and [`var`] read
//! the new name and, when it is unset, the old one, so scripts and shells
//! that still export the old names keep working. Other names pass through
//! to `std::env` unchanged.

use std::ffi::OsString;

/// The settings' prefix.
pub const PREFIX: &str = "OXIDE_HOUR_";
/// The prefix up to 1.0.0, still read when the new name is unset.
pub const OLD_PREFIX: &str = "IRON_DUNES_";

/// `std::env::var_os(name)`, falling back to the `IRON_DUNES_` spelling of
/// an `OXIDE_HOUR_` name.
pub fn var_os(name: &str) -> Option<OsString> {
    std::env::var_os(name).or_else(|| std::env::var_os(old_name(name)?))
}

/// `std::env::var(name)`, falling back to the `IRON_DUNES_` spelling of an
/// `OXIDE_HOUR_` name.
pub fn var(name: &str) -> Result<String, std::env::VarError> {
    match std::env::var(name) {
        Err(std::env::VarError::NotPresent) => match old_name(name) {
            Some(old) => std::env::var(old),
            None => Err(std::env::VarError::NotPresent),
        },
        found => found,
    }
}

/// The old spelling of `name`, if it is one of the port's settings.
pub fn old_name(name: &str) -> Option<String> {
    name.strip_prefix(PREFIX)
        .map(|rest| format!("{OLD_PREFIX}{rest}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_name_is_read_when_the_new_one_is_unset() {
        assert_eq!(
            old_name("OXIDE_HOUR_INSTALL").as_deref(),
            Some("IRON_DUNES_INSTALL")
        );
        assert_eq!(old_name("HOME"), None);
        // Names unique to this test, so parallel tests cannot see them.
        std::env::set_var("IRON_DUNES_ENV_TEST_A", "old");
        assert_eq!(var("OXIDE_HOUR_ENV_TEST_A").as_deref(), Ok("old"));
        assert_eq!(var_os("OXIDE_HOUR_ENV_TEST_A"), Some("old".into()));
        std::env::set_var("OXIDE_HOUR_ENV_TEST_A", "new");
        assert_eq!(var("OXIDE_HOUR_ENV_TEST_A").as_deref(), Ok("new"));
        assert_eq!(var_os("OXIDE_HOUR_ENV_TEST_A"), Some("new".into()));
        assert!(var("OXIDE_HOUR_ENV_TEST_UNSET").is_err());
    }
}
