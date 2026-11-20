//! Column-major 4x4 matrix helpers: the camera's view and projection
//! (`look_at`, `perspective`), products and the eye point of a view.

/// The camera's position from a perspective `view_proj` (column-major):
/// the point the clip x, y and w rows all take to zero.
pub fn eye_of(m: &[f32; 16]) -> [f32; 3] {
    let at = |row: usize, col: usize| m[col * 4 + row];
    let rows = [0, 1, 3];
    let a: [[f32; 3]; 3] = rows.map(|r| [at(r, 0), at(r, 1), at(r, 2)]);
    let b: [f32; 3] = rows.map(|r| -at(r, 3));
    let det = |m: &[[f32; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(&a);
    if d.abs() < 1e-12 {
        return [0.0; 3];
    }
    std::array::from_fn(|c| {
        let mut m = a;
        for (row, value) in m.iter_mut().zip(b) {
            row[c] = value;
        }
        det(&m) / d
    })
}

/// A column-major 4x4 matrix product `a * b`.
pub fn mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0; 16];
    for c in 0..4 {
        for r in 0..4 {
            out[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    out
}

pub(super) fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(super) fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(super) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn unit(v: [f32; 3]) -> [f32; 3] {
    let l = dot(v, v).sqrt();
    v.map(|c| c / l)
}

/// A right-handed look-at view matrix.
pub fn look_at(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> [f32; 16] {
    let f = unit(sub(target, eye));
    let s = unit(cross(f, up));
    let u = cross(s, f);
    [
        s[0],
        u[0],
        -f[0],
        0.0,
        s[1],
        u[1],
        -f[1],
        0.0,
        s[2],
        u[2],
        -f[2],
        0.0,
        -dot(s, eye),
        -dot(u, eye),
        dot(f, eye),
        1.0,
    ]
}

/// A right-handed perspective projection to wgpu's 0..1 depth, from the
/// horizontal field of view.
pub fn perspective(horizontal_fov: f32, aspect: f32, near: f32, far: f32) -> [f32; 16] {
    let tan_x = (horizontal_fov / 2.0).tan();
    let tan_y = tan_x / aspect;
    let (sx, sy) = (1.0 / tan_x, 1.0 / tan_y);
    let a = far / (near - far);
    [
        sx,
        0.0,
        0.0,
        0.0,
        0.0,
        sy,
        0.0,
        0.0,
        0.0,
        0.0,
        a,
        -1.0,
        0.0,
        0.0,
        a * near,
        0.0,
    ]
}
