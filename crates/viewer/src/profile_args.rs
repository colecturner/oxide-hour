//! `--profile <stock|mod|shockwave|shockwave+classic>` and `--mod-dir <dir>`,
//! accepted before or after any mode's own flags. They set
//! `OXIDE_HOUR_PROFILE` and `OXIDE_HOUR_MOD_DIR`, which every
//! `InstallPaths::from_env` reads, so each file system the viewer opens
//! (data, models, windows, audio, maps) sees the same game profile.

const FLAGS: [(&str, &str); 2] = [
    ("--profile", "OXIDE_HOUR_PROFILE"),
    ("--mod-dir", "OXIDE_HOUR_MOD_DIR"),
];

/// Remove the profile flags from `args`, exporting their values; also
/// whether any was given. Call it before any thread starts.
pub fn strip(args: Vec<String>) -> Result<(Vec<String>, bool), String> {
    let mut flagged = false;
    let mut kept = Vec::with_capacity(args.len());
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match FLAGS.iter().find(|(flag, _)| *flag == arg) {
            Some((flag, var)) => {
                let value = iter.next().ok_or(format!("{flag} needs a value"))?;
                std::env::set_var(var, value);
                flagged = true;
            }
            None => kept.push(arg),
        }
    }
    // Fail early on a bad profile rather than in the first file system.
    oxide_hour_tools::headless::profile_from_env().map_err(|e| e.to_string())?;
    Ok((kept, flagged))
}
