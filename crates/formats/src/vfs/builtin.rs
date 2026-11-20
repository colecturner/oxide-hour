//! Not in retail: the port's own art, carried in the program and found by
//! every [`super::FileSystem`] before the game's files. Today that is the
//! secret unit's model, animations and textures (original work, made with
//! `iron-dunes-tools glb-to-w3d` and committed under
//! `crates/logic/assets/kaiju/`; `crates/port-tools/build.rs` hashes them
//! into the build identity). Every name starts `IDTect`, which no game
//! file uses, so the overlay shadows nothing, and nothing enumerates it:
//! a game that never asks for these names reads exactly what it did.

macro_rules! kaiju {
    ($dir:literal, $file:literal) => {
        (
            concat!($dir, "\\", $file).as_bytes(),
            include_bytes!(concat!("../../../logic/assets/kaiju/", $file)).as_slice(),
        )
    };
}

/// Each built-in file's game path and bytes.
pub static BUILTIN: &[(&[u8], &[u8])] = &[
    kaiju!("Art\\W3D", "IDTectonyx.w3d"),
    kaiju!("Art\\W3D", "IDTectonyx_IDLA.w3d"),
    kaiju!("Art\\W3D", "IDTectonyx_WLKA.w3d"),
    kaiju!("Art\\W3D", "IDTectonyx_CHGA.w3d"),
    kaiju!("Art\\W3D", "IDTectonyx_ATKA.w3d"),
    kaiju!("Art\\W3D", "IDTectonyx_ATKB.w3d"),
    kaiju!("Art\\W3D", "IDTectonyx_DIEA.w3d"),
    kaiju!("Art\\W3D", "IDTectonyx_EMER.w3d"),
    kaiju!("Art\\W3D", "IDTectonyx_STOM.w3d"),
    kaiju!("Art\\W3D", "IDTectonyx_ROAR.w3d"),
    kaiju!("Art\\Textures", "IDTectonyx_D.tga"),
    kaiju!("Art\\Textures", "IDTectonyx_E.tga"),
    kaiju!("Art\\Textures", "IDTectonyx_DH.tga"),
    kaiju!("Art\\Textures", "IDTectBeam.tga"),
    // The portrait and button cameos and the mapped images that cut them
    // (read by the viewer's ImageLoader, never by the simulation).
    kaiju!("Art\\Textures", "IDTectCameos.tga"),
    kaiju!("Data\\INI", "IDTectImages.ini"),
    // Its sounds (tools/kaiju_sounds.py) and their audio events (read by
    // the viewer's audio bank).
    kaiju!("Data\\INI", "IDTectAudio.ini"),
    kaiju!("Data\\Audio\\Sounds", "IDTectGrowla.wav"),
    kaiju!("Data\\Audio\\Sounds", "IDTectGrowlb.wav"),
    kaiju!("Data\\Audio\\Sounds", "IDTectGrowlc.wav"),
    kaiju!("Data\\Audio\\Sounds", "IDTectGrunta.wav"),
    kaiju!("Data\\Audio\\Sounds", "IDTectGruntb.wav"),
    kaiju!("Data\\Audio\\Sounds", "IDTectRoara.wav"),
    kaiju!("Data\\Audio\\Sounds", "IDTectRoarb.wav"),
    kaiju!("Data\\Audio\\Sounds", "IDTectRoarBig.wav"),
    kaiju!("Data\\Audio\\Sounds", "IDTectStepa.wav"),
    kaiju!("Data\\Audio\\Sounds", "IDTectStepb.wav"),
    kaiju!("Data\\Audio\\Sounds", "IDTectStomp.wav"),
    kaiju!("Data\\Audio\\Sounds", "IDTectDig.wav"),
];

/// The built-in file named `name` (any case, either separator, up to a
/// NUL).
pub(super) fn find(name: &[u8]) -> Option<usize> {
    let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
    let name = &name[..end];
    // Cheap first: every built-in name holds `IDTect`.
    if !name.windows(6).any(|w| w.eq_ignore_ascii_case(b"idtect")) {
        return None;
    }
    let same = |a: u8, b: u8| {
        let a = if a == b'/' { b'\\' } else { a };
        a.eq_ignore_ascii_case(&b)
    };
    BUILTIN.iter().position(|(builtin, _)| {
        builtin.len() == name.len() && name.iter().zip(builtin.iter()).all(|(&a, &b)| same(a, b))
    })
}
