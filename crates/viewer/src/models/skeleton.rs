//! [`Skeleton`]: a model's hierarchy and its pose (`HTreeClass`), and the
//! row-major transform maths the models use.

use super::*;

/// A model's hierarchy (`HTreeClass`): each pivot's parent, its base
/// transform relative to the parent, and its lowercase name.
#[derive(Debug, Clone, PartialEq)]
pub struct Skeleton {
    pub parents: Vec<Option<usize>>,
    pub base: Vec<Rows>,
    pub names: Vec<Vec<u8>>,
}

impl Skeleton {
    /// A single root bone, for a mesh without a hierarchy.
    pub fn single() -> Self {
        Self {
            parents: vec![None],
            base: vec![IDENTITY],
            names: vec![b"root".to_vec()],
        }
    }

    pub fn from_hierarchy(tree: &Hierarchy) -> Self {
        let mut s = Self {
            parents: Vec::with_capacity(tree.pivots.len()),
            base: Vec::with_capacity(tree.pivots.len()),
            names: Vec::with_capacity(tree.pivots.len()),
        };
        for (i, pivot) in tree.pivots.iter().enumerate() {
            s.parents.push(pivot.parent.filter(|&p| p < i));
            s.base.push(pivot_rows(pivot.translation, pivot.rotation));
            s.names.push(pivot.name.to_ascii_lowercase());
        }
        if s.parents.is_empty() {
            return Self::single();
        }
        s
    }

    /// Whether `bone` lies below `ancestor` (`doHideShowBoneSubObjs`' walk
    /// up the parents from the bone, which stops at the root).
    pub fn below(&self, bone: usize, ancestor: usize) -> bool {
        let mut b = bone;
        while b != 0 {
            b = self.parents.get(b).copied().flatten().unwrap_or(0);
            if b == ancestor {
                return true;
            }
        }
        false
    }

    pub fn bone_count(&self) -> usize {
        self.parents.len()
    }

    /// The pivot named `name` (any case), as `HTreeClass::Get_Bone_Index`.
    pub fn bone(&self, name: &[u8]) -> Option<usize> {
        self.names.iter().position(|n| n.eq_ignore_ascii_case(name))
    }

    /// `HTreeClass::Base_Update` / `Anim_Update` from `root`, appending each
    /// bone's world transform to `out`: the root pivot takes `root`; every
    /// other its parent's transform times its base transform, then (with
    /// an animation) translated by and rotated by the animation's values at
    /// `frame`, then times its captured control transform, if any.
    pub fn pose(
        &self,
        root: &Rows,
        anim: Option<(&Animation, f32)>,
        captures: &[(usize, Rows)],
        out: &mut Vec<Rows>,
    ) {
        let start = out.len();
        for i in 0..self.bone_count() {
            let mut m = match (i, self.parents[i]) {
                (0, _) => *root,
                (_, Some(p)) => multiply(&out[start + p], &self.base[i]),
                (_, None) => multiply(root, &self.base[i]),
            };
            if i > 0 {
                if let Some((a, frame)) = anim {
                    let (t, q) = a.sample(i, frame);
                    m = multiply(&m, &pivot_rows(t, q));
                }
                for (bone, cap) in captures {
                    if *bone == i {
                        m = multiply(&m, cap);
                    }
                }
            }
            out.push(m);
        }
    }
}

/// `HLodClass::Update_Sub_Object_Transforms`' `Set_Animation_Hidden`: the
/// sub-objects on a bone the animation hides at `frame` are not drawn, so
/// the posed bone (`bones`, from the root) collapses. A captured bone
/// (a turret's) is always shown.
pub fn collapse_hidden_bones(
    anim: &Animation,
    frame: f32,
    captures: &[(usize, Rows)],
    bones: &mut [Rows],
) {
    for (i, rows) in bones.iter_mut().enumerate().skip(1) {
        if !anim.visible(i, frame) && !captures.iter().any(|(b, _)| *b == i) {
            *rows = [[0.0; 4]; 3];
        }
    }
}

/// A rigid transform's three rows (rotation and translation).
pub type Rows = [[f32; 4]; 3];

pub const IDENTITY: Rows = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

/// `AABoxClass::Transform`: the centre moved, the extents the box's
/// rotated corners reach.
pub fn transform_box(m: &Rows, (c, e): ([f32; 3], [f32; 3])) -> ([f32; 3], [f32; 3]) {
    let center = [0, 1, 2].map(|r| m[r][0] * c[0] + m[r][1] * c[1] + m[r][2] * c[2] + m[r][3]);
    let extent =
        [0, 1, 2].map(|r| m[r][0].abs() * e[0] + m[r][1].abs() * e[1] + m[r][2].abs() * e[2]);
    (center, extent)
}

pub fn multiply(a: &Rows, b: &Rows) -> Rows {
    let mut out = [[0.0; 4]; 3];
    for r in 0..3 {
        for c in 0..4 {
            let mut v = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
            if c == 3 {
                v += a[r][3];
            }
            out[r][c] = v;
        }
    }
    out
}

#[cfg(test)]
pub(super) fn transform_point(m: &Rows, p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
}

pub(super) fn transform_normal(m: &Rows, n: [f32; 3]) -> [f32; 3] {
    let v = [0, 1, 2].map(|r| m[r][0] * n[0] + m[r][1] * n[1] + m[r][2] * n[2]);
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 0.0 {
        v.map(|c| c / l)
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// A pivot's translation and quaternion (x, y, z, w) as rows.
pub(super) fn pivot_rows(t: [f32; 3], q: [f32; 4]) -> Rows {
    let [x, y, z, w] = q;
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - z * w),
            2.0 * (z * x + y * w),
            t[0],
        ],
        [
            2.0 * (x * y + z * w),
            1.0 - 2.0 * (z * z + x * x),
            2.0 * (y * z - x * w),
            t[1],
        ],
        [
            2.0 * (z * x - y * w),
            2.0 * (y * z + x * w),
            1.0 - 2.0 * (y * y + x * x),
            t[2],
        ],
    ]
}
