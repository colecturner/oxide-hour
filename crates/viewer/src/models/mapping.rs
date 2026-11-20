//! Texture coordinate mappers of a material pass's stage
//! (`W3DMAPPING_*`: grid, edge and linear offset scrolling), parsed from the
//! stage's mapper arguments.

/// How a part's first texture stage takes its coordinates
/// (`VertexMaterialClass::Init_From_Material3`'s stage 0 mapper).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mapping {
    /// The mesh's own coordinates.
    Uv,
    /// `EnvironmentMapperClass`: the camera space reflection vector,
    /// scaled by a half and moved by a half.
    Environment,
    /// `ClassicEnvironmentMapperClass`: the camera space normal, so.
    CheapEnvironment,
    /// `EdgeMapperClass`: u is half the camera space normal's (or with
    /// `UseReflect`, the reflection vector's) z plus a half, v the
    /// mapper's running `VOffset` ([`EdgeMapper`]).
    Edge { reflect: bool },
}

/// `W3DVERTMAT_STAGE*_MAPPING_EDGE`.
pub(super) const MAPPING_EDGE: u32 = 17;

/// `W3DVERTMAT_STAGE*_MAPPING_GRID`.
pub(super) const MAPPING_GRID: u32 = 7;

/// A stage's mapper (`Init_From_Material3`'s switches on
/// `W3DVERTMAT_STAGE0_MAPPING_MASK` and stage 1's) as far as it picks the
/// coordinates' source, with the stage's mapper arguments; the mappers
/// not drawn yet keep the mesh's coordinates.
pub fn stage_mapping(attributes: u32, args: &[u8], stage: usize) -> Mapping {
    let shift = if stage == 0 { 16 } else { 8 };
    match (attributes >> shift) & 0xff {
        1 => Mapping::Environment,
        2 => Mapping::CheapEnvironment,
        MAPPING_EDGE => Mapping::Edge {
            reflect: ini_bool(args, "UseReflect", false),
        },
        _ => Mapping::Uv,
    }
}

/// A texture stage's animated mapper: the texture matrix it computes
/// from the sync time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StageMapper {
    Linear(UvScroll),
    Grid(GridMapper),
    Edge(EdgeMapper),
}

impl StageMapper {
    /// The stage's mapper when it is one that moves with time.
    pub fn of(attributes: u32, args: &[u8], stage: usize) -> Option<Self> {
        let shift = if stage == 0 { 16 } else { 8 };
        match (attributes >> shift) & 0xff {
            MAPPING_GRID => Some(Self::Grid(GridMapper::of(args))),
            MAPPING_EDGE => Some(Self::Edge(EdgeMapper::of(args))),
            _ => UvScroll::of(attributes, args, stage).map(Self::Linear),
        }
    }

    /// The texture matrix's scale and offset after `ms` of sync time (an
    /// edge mapper's: the z scale, 0, the u offset, then v).
    pub fn at(&self, ms: f64) -> [f32; 4] {
        match self {
            Self::Linear(s) => s.at(ms),
            Self::Grid(g) => g.at(ms),
            Self::Edge(e) => e.at(ms),
        }
    }
}

/// `GridTextureMapperClass`: a texture of `2^Log2Width` square cells
/// played as frames, `FPS` a second, by moving the coordinates (the mesh
/// maps one cell) to the current frame's cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridMapper {
    /// `MSPerFrame`: `(unsigned int)(1000 / |fps|)`, 1 when still.
    pub ms_per_frame: u32,
    /// `Sign`: 1 forwards, -1 backwards, 0 still (`FPS=0`).
    pub sign: i32,
    pub log2_width: u32,
    /// `LastFrame`: `Last`, or every cell when 0.
    pub last_frame: u32,
    /// `Offset % LastFrame`, the first frame (counted from the end when
    /// backwards).
    pub offset: u32,
}

impl GridMapper {
    /// `GridTextureMapperClass(const INIClass &, ...)` and `initialize`.
    pub fn of(args: &[u8]) -> Self {
        let fps = ini_value(args, "FPS").map_or(1.0, atof);
        let log2_width = ini_int(args, "Log2Width", 1) as u32;
        let width = 1u32.wrapping_shl(log2_width);
        let mut last_frame = ini_int(args, "Last", 0) as u32;
        if last_frame == 0 {
            last_frame = width.wrapping_mul(width);
        }
        let offset = (ini_int(args, "Offset", 0) as u32)
            .checked_rem(last_frame)
            .unwrap_or(0);
        let (sign, ms_per_frame) = if fps == 0.0 {
            (0, 1)
        } else {
            (
                if fps < 0.0 { -1 } else { 1 },
                ((1000.0 / fps.abs()) as u32).max(1),
            )
        };
        Self {
            ms_per_frame,
            sign,
            log2_width,
            last_frame,
            offset,
        }
    }

    /// The frame after `ms`: `update_temporal_state` run on from the
    /// first frame, whole frames of `MSPerFrame` at a time.
    pub fn frame(&self, ms: f64) -> u32 {
        let last = i64::from(self.last_frame.max(1));
        let start = if self.sign >= 0 {
            i64::from(self.offset)
        } else {
            last - 1 - i64::from(self.offset)
        };
        let steps = (ms.max(0.0) as u64 / u64::from(self.ms_per_frame)) as i64;
        (start + steps.wrapping_mul(i64::from(self.sign))).rem_euclid(last) as u32
    }

    /// `calculate_uv_offset` of the frame: its cell's column and row
    /// over the grid's width.
    pub fn at(&self, ms: f64) -> [f32; 4] {
        let frame = self.frame(ms);
        let row_mask = !(u32::MAX.wrapping_shl(self.log2_width));
        let col_mask = row_mask.wrapping_shl(self.log2_width);
        let x = frame & row_mask;
        let y = (frame & col_mask).wrapping_shr(self.log2_width);
        let oo = 1.0 / 1u32.wrapping_shl(self.log2_width) as f32;
        [1.0, 1.0, x as f32 * oo, y as f32 * oo]
    }
}

/// `EdgeMapperClass`'s arguments: `VPerSec` and `VStart` (`UseReflect`
/// is in [`Mapping::Edge`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeMapper {
    pub v_per_sec: f32,
    pub v_start: f32,
}

impl EdgeMapper {
    pub fn of(args: &[u8]) -> Self {
        Self {
            v_per_sec: ini_value(args, "VPerSec").map_or(0.0, atof),
            v_start: ini_value(args, "VStart").map_or(0.0, atof),
        }
    }

    /// `Calculate_Texture_Matrix`: `VOffset` runs on at `VPerSec` and
    /// keeps its fraction; u is half of z plus a half.
    pub fn at(&self, ms: f64) -> [f32; 4] {
        let v = f64::from(self.v_start) + ms * 0.001 * f64::from(self.v_per_sec);
        [0.5, 0.0, 0.5, (v - v.floor()) as f32]
    }
}

/// `INIClass::Get_Bool`: the value's first letter, `Y`, `T` or `1` true
/// and `N`, `F` or `0` false, else the default.
pub(super) fn ini_bool(args: &[u8], key: &str, default: bool) -> bool {
    match ini_value(args, key)
        .and_then(|v| v.first())
        .map(u8::to_ascii_uppercase)
    {
        Some(b'Y' | b'T' | b'1') => true,
        Some(b'N' | b'F' | b'0') => false,
        _ => default,
    }
}

/// `INIClass::Get_Int`: `atoi` of the value, else the default.
pub(super) fn ini_int(args: &[u8], key: &str, default: i32) -> i32 {
    let Some(v) = ini_value(args, key) else {
        return default;
    };
    let (neg, digits) = match v.first() {
        Some(b'-') => (true, &v[1..]),
        Some(b'+') => (false, &v[1..]),
        _ => (false, v),
    };
    let n = digits
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .fold(0i32, |n, &b| {
            n.wrapping_mul(10).wrapping_add(i32::from(b - b'0'))
        });
    if neg {
        n.wrapping_neg()
    } else {
        n
    }
}

/// `LinearOffsetTextureMapperClass`, a vertex material stage's
/// `W3DVERTMAT_STAGE*_MAPPING_LINEAR_OFFSET` mapper: its coordinates
/// scaled, then moved by an offset that runs on with the sync time
/// (`Calculate_Texture_Matrix`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UvScroll {
    /// `UVOffsetDeltaPerMS`: `UPerSec` and `VPerSec` times -0.001 (the
    /// "horrible disgusting legacy" sign).
    pub per_ms: [f32; 2],
    /// `UOffset` and `VOffset`.
    pub start: [f32; 2],
    /// `UScale` and `VScale`.
    pub scale: [f32; 2],
    /// `ClampFix`: clamped to the scale rather than wrapped.
    pub clamp: bool,
}

/// `W3DVERTMAT_STAGE0_MAPPING_LINEAR_OFFSET`, shifted per stage.
pub(super) const MAPPING_LINEAR_OFFSET: u32 = 4;

impl UvScroll {
    /// The stage's mapper when it is a linear offset one, read from its
    /// arguments as `VertexMaterialClass::Parse_Mapping_Args` reads them
    /// (the `[Args]` section of an `INIClass`).
    pub fn of(attributes: u32, args: &[u8], stage: usize) -> Option<Self> {
        let shift = if stage == 0 { 16 } else { 8 };
        if (attributes >> shift) & 0xff != MAPPING_LINEAR_OFFSET {
            return None;
        }
        let float = |key: &str, default: f32| ini_value(args, key).map_or(default, atof);
        Some(Self {
            per_ms: [
                float("UPerSec", 0.0) * -0.001,
                float("VPerSec", 0.0) * -0.001,
            ],
            start: [float("UOffset", 0.0), float("VOffset", 0.0)],
            scale: [float("UScale", 1.0), float("VScale", 1.0)],
            clamp: ini_value(args, "ClampFix")
                .is_some_and(|v| matches!(v.first(), Some(b'1' | b't' | b'T' | b'y' | b'Y'))),
        })
    }

    /// The texture matrix's scale and offset after `ms` of sync time:
    /// the offset wraps into [0, 1), or with `ClampFix` stays within the
    /// scale either way.
    pub fn at(&self, ms: f64) -> [f32; 4] {
        let offset = [0, 1].map(|i| {
            let o = f64::from(self.start[i]) + f64::from(self.per_ms[i]) * ms;
            if self.clamp {
                let s = f64::from(self.scale[i]).abs();
                o.clamp(-s, s) as f32
            } else {
                (o - o.floor()) as f32
            }
        });
        [self.scale[0], self.scale[1], offset[0], offset[1]]
    }
}

/// `INIClass::Get_String` of a key in mapper arguments: lines of
/// `Key=Value`, keys matched without case.
pub(super) fn ini_value<'a>(args: &'a [u8], key: &str) -> Option<&'a [u8]> {
    args.split(|&b| b == b'\n' || b == b'\r').find_map(|line| {
        let eq = line.iter().position(|&b| b == b'=')?;
        line[..eq]
            .trim_ascii()
            .eq_ignore_ascii_case(key.as_bytes())
            .then(|| line[eq + 1..].trim_ascii())
    })
}

/// `atof`: the longest leading number, 0 when there is none.
pub(super) fn atof(v: &[u8]) -> f32 {
    let end = v
        .iter()
        .position(|&b| !(b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E')))
        .unwrap_or(v.len());
    (1..=end)
        .rev()
        .find_map(|n| std::str::from_utf8(&v[..n]).ok()?.parse::<f32>().ok())
        .unwrap_or(0.0)
}
