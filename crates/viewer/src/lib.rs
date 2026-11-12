//! A top-down debug view of the simulation: a shaded height map with each
//! live object drawn as a marker in its player's colour. It only reads the
//! game state and needs no third-party crates; frames are plain RGB24.

/// `MAP_XY_FACTOR`: world units per height-map cell.
pub const MAP_XY_FACTOR: f32 = 10.0;
/// `MAP_HEIGHT_SCALE`: world units per height-map step.
pub const MAP_HEIGHT_SCALE: f32 = MAP_XY_FACTOR / 16.0;

/// An RGB24 image, rows top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

impl Image {
    pub fn new(width: usize, height: usize, rgb: [u8; 3]) -> Self {
        let mut pixels = Vec::with_capacity(width * height * 3);
        for _ in 0..width * height {
            pixels.extend_from_slice(&rgb);
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    pub fn get(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width + x) * 3;
        [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2]]
    }

    /// Set one pixel; off-image coordinates are ignored.
    pub fn set(&mut self, x: i32, y: i32, rgb: [u8; 3]) {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return;
        }
        let i = (y as usize * self.width + x as usize) * 3;
        self.pixels[i..i + 3].copy_from_slice(&rgb);
    }

    /// Fill the pixels whose centres lie within `radius` of `(cx, cy)`,
    /// at least the one pixel under the centre.
    pub fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, rgb: [u8; 3]) {
        let r = radius.max(0.5);
        let (x0, x1) = ((cx - r).floor() as i32, (cx + r).ceil() as i32);
        let (y0, y1) = ((cy - r).floor() as i32, (cy + r).ceil() as i32);
        let mut any = false;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                if dx * dx + dy * dy <= r * r {
                    self.set(x, y, rgb);
                    any = true;
                }
            }
        }
        if !any {
            self.set(cx.floor() as i32, cy.floor() as i32, rgb);
        }
    }

    /// Fill the square of half-size `half` around `(cx, cy)`, with an
    /// optional one-pixel outline.
    pub fn fill_square(
        &mut self,
        cx: f32,
        cy: f32,
        half: f32,
        rgb: [u8; 3],
        outline: Option<[u8; 3]>,
    ) {
        let h = half.max(0.5);
        let (x0, x1) = ((cx - h).round() as i32, (cx + h).round() as i32);
        let (y0, y1) = ((cy - h).round() as i32, (cy + h).round() as i32);
        let (x1, y1) = (x1.max(x0 + 1), y1.max(y0 + 1));
        for y in y0..y1 {
            for x in x0..x1 {
                let edge = x == x0 || y == y0 || x == x1 - 1 || y == y1 - 1;
                self.set(x, y, if edge { outline.unwrap_or(rgb) } else { rgb });
            }
        }
    }

    /// Draw `text` (digits, space, `/` and `:` only) with the built-in 3x5
    /// font, each font pixel `size` image pixels, top-left at `(x, y)`.
    pub fn draw_text(&mut self, x: i32, y: i32, size: i32, text: &str, rgb: [u8; 3]) {
        let mut pen = x;
        for c in text.chars() {
            if let Some(rows) = glyph(c) {
                for (row, bits) in rows.iter().enumerate() {
                    for col in 0..3 {
                        if bits & (0b100 >> col) != 0 {
                            for dy in 0..size {
                                for dx in 0..size {
                                    self.set(
                                        pen + col * size + dx,
                                        y + row as i32 * size + dy,
                                        rgb,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            pen += 4 * size;
        }
    }

    /// The image as a binary PPM (`P6`) file.
    pub fn to_ppm(&self) -> Vec<u8> {
        let mut out = format!("P6\n{} {}\n255\n", self.width, self.height).into_bytes();
        out.extend_from_slice(&self.pixels);
        out
    }
}

/// The 3x5 glyph of `c`, one row of three bits per entry, high bit left.
fn glyph(c: char) -> Option<[u8; 5]> {
    Some(match c {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b010, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        ':' => [0b000, 0b010, 0b000, 0b010, 0b000],
        '/' => [0b001, 0b001, 0b010, 0b100, 0b100],
        ' ' => [0; 5],
        _ => return None,
    })
}

/// How the playable area maps onto the image: world `+x` to the right and
/// world `+y` up (the map's first row at the bottom, as the world builder
/// shows it).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapView {
    /// The height-map cell at world `(0, 0)` (the border size).
    pub border: i32,
    /// Playable cells across and down.
    pub cells_x: i32,
    pub cells_y: i32,
    /// Image pixels per cell.
    pub scale: f32,
}

impl MapView {
    pub fn width(&self) -> usize {
        (self.cells_x as f32 * self.scale).round() as usize
    }

    pub fn height(&self) -> usize {
        (self.cells_y as f32 * self.scale).round() as usize
    }

    /// The image point of world `(x, y)`.
    pub fn to_pixel(&self, x: f32, y: f32) -> (f32, f32) {
        let px = x / MAP_XY_FACTOR * self.scale;
        let py = (self.cells_y as f32 - y / MAP_XY_FACTOR) * self.scale;
        (px, py)
    }

    /// The world point at the centre of image pixel `(px, py)`.
    pub fn to_world(&self, px: usize, py: usize) -> (f32, f32) {
        let x = (px as f32 + 0.5) / self.scale * MAP_XY_FACTOR;
        let y = (self.cells_y as f32 - (py as f32 + 0.5) / self.scale) * MAP_XY_FACTOR;
        (x, y)
    }
}

/// The terrain colour of a point at `height` (world units) between `low`
/// and `high`, lit by `light` in `[0, 1]`.
pub fn terrain_colour(height: f32, low: f32, high: f32, light: f32) -> [u8; 3] {
    let t = if high > low {
        ((height - low) / (high - low)).clamp(0.0, 1.0)
    } else {
        0.5
    };
    // Low ground a darker olive, high ground a pale sand.
    let lowc = [96.0, 98.0, 70.0];
    let highc = [214.0, 196.0, 150.0];
    let k = 0.35 + 0.65 * light.clamp(0.0, 1.0);
    let mut out = [0u8; 3];
    for i in 0..3 {
        out[i] = ((lowc[i] + (highc[i] - lowc[i]) * t) * k)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    out
}

/// Lambert light in `[0, 1]` of a surface with slopes `dzdx` and `dzdy`
/// (height per world unit), lit from the north-west and above.
pub fn hillshade(dzdx: f32, dzdy: f32) -> f32 {
    let normal = [-dzdx, -dzdy, 1.0];
    let len = (normal[0] * normal[0] + normal[1] * normal[1] + 1.0).sqrt();
    let light = [-0.5f32, 0.5, 0.707];
    let llen = (light[0] * light[0] + light[1] * light[1] + light[2] * light[2]).sqrt();
    let dot = (normal[0] * light[0] + normal[1] * light[1] + normal[2] * light[2]) / (len * llen);
    dot.clamp(0.0, 1.0)
}

/// Render the background: each pixel's height is read from `height_at`
/// (world units, at a world point), and `water_at` marks water.
pub fn render_terrain(
    view: &MapView,
    height_at: impl Fn(f32, f32) -> f32,
    water_at: impl Fn(f32, f32) -> bool,
) -> Image {
    let (w, h) = (view.width(), view.height());
    let mut heights = vec![0f32; w * h];
    for py in 0..h {
        for px in 0..w {
            let (x, y) = view.to_world(px, py);
            heights[py * w + px] = height_at(x, y);
        }
    }
    let low = heights.iter().copied().fold(f32::INFINITY, f32::min);
    let high = heights.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let step = MAP_XY_FACTOR / view.scale;
    let mut image = Image::new(w, h, [0, 0, 0]);
    for py in 0..h {
        for px in 0..w {
            let at = |x: usize, y: usize| heights[y.min(h - 1) * w + x.min(w - 1)];
            let (l, r) = (at(px.saturating_sub(1), py), at(px + 1, py));
            // Image rows run against world y.
            let (up, down) = (at(px, py.saturating_sub(1)), at(px, py + 1));
            let dzdx = (r - l) / (2.0 * step);
            let dzdy = (up - down) / (2.0 * step);
            let (x, y) = view.to_world(px, py);
            let rgb = if water_at(x, y) {
                [46, 84, 132]
            } else {
                terrain_colour(heights[py * w + px], low, high, hillshade(dzdx, dzdy))
            };
            image.set(px as i32, py as i32, rgb);
        }
    }
    image
}

/// A player's `0xAARRGGBB` colour as RGB, with the neutral white made a
/// grey that shows on the light terrain.
pub fn player_rgb(argb: u32) -> [u8; 3] {
    if argb & 0x00ff_ffff == 0x00ff_ffff {
        return [150, 150, 150];
    }
    [(argb >> 16) as u8, (argb >> 8) as u8, argb as u8]
}

/// A darker shade of `rgb`, for outlines.
pub fn darken(rgb: [u8; 3]) -> [u8; 3] {
    rgb.map(|c| c / 3)
}

/// What part of a drawn frame a window shows: `zoom` times the scale that
/// fits the whole frame in the window, centred on the frame point
/// `centre` (frame pixels).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub zoom: f32,
    pub centre: (f32, f32),
}

impl Viewport {
    /// The whole frame, centred.
    pub fn fitted(frame: (usize, usize)) -> Self {
        Self {
            zoom: 1.0,
            centre: (frame.0 as f32 / 2.0, frame.1 as f32 / 2.0),
        }
    }

    /// Window pixels per frame pixel.
    pub fn scale(&self, window: (usize, usize), frame: (usize, usize)) -> f32 {
        let fit =
            (window.0 as f32 / frame.0.max(1) as f32).min(window.1 as f32 / frame.1.max(1) as f32);
        fit * self.zoom
    }

    /// The frame point under window point `(wx, wy)`.
    pub fn to_frame(
        &self,
        wx: f32,
        wy: f32,
        window: (usize, usize),
        frame: (usize, usize),
    ) -> (f32, f32) {
        let s = self.scale(window, frame);
        (
            self.centre.0 + (wx - window.0 as f32 / 2.0) / s,
            self.centre.1 + (wy - window.1 as f32 / 2.0) / s,
        )
    }

    /// Multiply the zoom by `factor` (kept within 1x to 32x), keeping the
    /// frame point under window point `(wx, wy)` where it is.
    pub fn zoom_at(
        &mut self,
        factor: f32,
        wx: f32,
        wy: f32,
        window: (usize, usize),
        frame: (usize, usize),
    ) {
        let before = self.to_frame(wx, wy, window, frame);
        self.zoom = (self.zoom * factor).clamp(1.0, 32.0);
        let after = self.to_frame(wx, wy, window, frame);
        self.centre.0 += before.0 - after.0;
        self.centre.1 += before.1 - after.1;
        self.clamp_centre(frame);
    }

    /// Move the view by `(dx, dy)` window widths/heights.
    pub fn pan(&mut self, dx: f32, dy: f32, window: (usize, usize), frame: (usize, usize)) {
        let s = self.scale(window, frame);
        self.centre.0 += dx * window.0 as f32 / s;
        self.centre.1 += dy * window.1 as f32 / s;
        self.clamp_centre(frame);
    }

    fn clamp_centre(&mut self, frame: (usize, usize)) {
        self.centre.0 = self.centre.0.clamp(0.0, frame.0 as f32);
        self.centre.1 = self.centre.1.clamp(0.0, frame.1 as f32);
    }

    /// Draw `frame` into a window buffer of `0x00RRGGBB` pixels, nearest
    /// frame pixel for each window pixel, `background` outside the frame.
    pub fn blit(&self, frame: &Image, window: (usize, usize), out: &mut [u32], background: u32) {
        let size = (frame.width, frame.height);
        let s = self.scale(window, size);
        let x0 = self.centre.0 - window.0 as f32 / 2.0 / s;
        let y0 = self.centre.1 - window.1 as f32 / 2.0 / s;
        let columns: Vec<Option<usize>> = (0..window.0)
            .map(|wx| {
                let fx = (x0 + (wx as f32 + 0.5) / s).floor();
                (fx >= 0.0 && (fx as usize) < frame.width).then_some(fx as usize)
            })
            .collect();
        for wy in 0..window.1 {
            let row = &mut out[wy * window.0..(wy + 1) * window.0];
            let fy = (y0 + (wy as f32 + 0.5) / s).floor();
            if fy < 0.0 || fy as usize >= frame.height {
                row.fill(background);
                continue;
            }
            let base = fy as usize * frame.width;
            for (pixel, column) in row.iter_mut().zip(&columns) {
                *pixel = column.map_or(background, |fx| {
                    let i = (base + fx) * 3;
                    let p = &frame.pixels[i..i + 3];
                    (u32::from(p[0]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[2])
                });
            }
        }
    }
}

impl Image {
    /// An image from `0x00RRGGBB` pixels.
    pub fn from_xrgb(width: usize, height: usize, xrgb: &[u32]) -> Self {
        let mut pixels = Vec::with_capacity(width * height * 3);
        for p in &xrgb[..width * height] {
            pixels.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    /// The image as a PNG file: RGB, 8 bits, its zlib stream made of
    /// uncompressed deflate blocks.
    pub fn to_png(&self) -> Vec<u8> {
        let mut raw = Vec::with_capacity((self.width * 3 + 1) * self.height);
        for row in self.pixels.chunks(self.width * 3) {
            raw.push(0);
            raw.extend_from_slice(row);
        }
        let mut zlib = vec![0x78, 0x01];
        let mut blocks = raw.chunks(65_535).peekable();
        if blocks.peek().is_none() {
            zlib.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
        }
        while let Some(block) = blocks.next() {
            let len = block.len() as u16;
            zlib.push(u8::from(blocks.peek().is_none()));
            zlib.extend_from_slice(&len.to_le_bytes());
            zlib.extend_from_slice(&(!len).to_le_bytes());
            zlib.extend_from_slice(block);
        }
        zlib.extend_from_slice(&adler32(&raw).to_be_bytes());
        let mut header = Vec::with_capacity(13);
        header.extend_from_slice(&(self.width as u32).to_be_bytes());
        header.extend_from_slice(&(self.height as u32).to_be_bytes());
        header.extend_from_slice(&[8, 2, 0, 0, 0]);
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        png_chunk(&mut out, b"IHDR", &header);
        png_chunk(&mut out, b"IDAT", &zlib);
        png_chunk(&mut out, b"IEND", &[]);
        out
    }
}

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// The CRC-32 (polynomial `0xEDB88320`) PNG chunks carry.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fitted_view_shows_the_whole_frame_and_zooms_about_the_cursor() {
        let (window, frame) = ((200, 100), (100, 100));
        let mut v = Viewport::fitted(frame);
        assert_eq!(v.scale(window, frame), 1.0);
        assert_eq!(v.to_frame(100.0, 50.0, window, frame), (50.0, 50.0));
        assert_eq!(v.to_frame(50.0, 0.0, window, frame), (0.0, 0.0));
        let under = v.to_frame(60.0, 20.0, window, frame);
        v.zoom_at(2.0, 60.0, 20.0, window, frame);
        assert_eq!(v.zoom, 2.0);
        let again = v.to_frame(60.0, 20.0, window, frame);
        assert!((again.0 - under.0).abs() < 1e-4 && (again.1 - under.1).abs() < 1e-4);
        v.zoom_at(0.01, 0.0, 0.0, window, frame);
        assert_eq!(v.zoom, 1.0);
        v.pan(10.0, 0.0, window, frame);
        assert_eq!(v.centre.0, 100.0);
    }

    #[test]
    fn a_blit_samples_the_nearest_frame_pixel_and_fills_outside() {
        let mut frame = Image::new(2, 1, [0, 0, 0]);
        frame.set(1, 0, [0x12, 0x34, 0x56]);
        let v = Viewport::fitted((2, 1));
        let mut out = vec![0u32; 4 * 4];
        v.blit(&frame, (4, 4), &mut out, 7);
        // Scale 2: the 2x1 frame covers rows 1-2 of the 4x4 window.
        assert_eq!(out[0], 7);
        assert_eq!(out[4], 0);
        assert_eq!(out[4 + 3], 0x123456);
        assert_eq!(out[12], 7);
        let image = Image::from_xrgb(4, 4, &out);
        assert_eq!(image.get(3, 1), [0x12, 0x34, 0x56]);
    }

    #[test]
    fn a_png_has_its_signature_chunks_and_checksums() {
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        let png = Image::new(3, 2, [1, 2, 3]).to_png();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x03\0\0\0\x02\x08\x02"));
        assert!(png.ends_with(b"IEND\xae\x42\x60\x82"));
    }

    fn view() -> MapView {
        MapView {
            border: 30,
            cells_x: 100,
            cells_y: 50,
            scale: 2.0,
        }
    }

    #[test]
    fn world_origin_is_the_bottom_left_and_north_is_up() {
        let v = view();
        assert_eq!((v.width(), v.height()), (200, 100));
        assert_eq!(v.to_pixel(0.0, 0.0), (0.0, 100.0));
        assert_eq!(v.to_pixel(1000.0, 500.0), (200.0, 0.0));
        let (x, y) = v.to_world(0, 99);
        assert_eq!((x, y), (2.5, 2.5));
        let (px, py) = v.to_pixel(x, y);
        assert_eq!((px, py), (0.5, 99.5));
    }

    #[test]
    fn flat_ground_is_lit_evenly_and_slopes_facing_the_light_are_brighter() {
        let flat = hillshade(0.0, 0.0);
        assert!((flat - 0.707 / (0.5f32 * 0.5 + 0.5 * 0.5 + 0.707 * 0.707).sqrt()).abs() < 1e-5);
        // Ground rising to the east faces west, toward the light.
        assert!(hillshade(0.5, 0.0) > flat);
        assert!(hillshade(-0.5, 0.0) < flat);
        // Ground rising to the north faces south, away from it.
        assert!(hillshade(0.0, 0.5) < flat);
    }

    #[test]
    fn higher_ground_is_paler() {
        let low = terrain_colour(0.0, 0.0, 100.0, 1.0);
        let high = terrain_colour(100.0, 0.0, 100.0, 1.0);
        assert_eq!(low, [96, 98, 70]);
        assert_eq!(high, [214, 196, 150]);
        assert!(terrain_colour(100.0, 0.0, 100.0, 0.0)[0] < high[0]);
    }

    #[test]
    fn player_colours_unpack_and_neutral_is_grey() {
        assert_eq!(player_rgb(0xff12_3456), [0x12, 0x34, 0x56]);
        assert_eq!(player_rgb(0xffff_ffff), [150, 150, 150]);
        assert_eq!(darken([90, 30, 3]), [30, 10, 1]);
    }

    #[test]
    fn terrain_render_marks_water_and_shades_heights() {
        let v = MapView {
            border: 0,
            cells_x: 4,
            cells_y: 2,
            scale: 1.0,
        };
        let image = render_terrain(&v, |x, _| x, |x, _| x > 30.0);
        assert_eq!(image.get(3, 0), [46, 84, 132]);
        assert!(image.get(2, 0)[0] > image.get(0, 0)[0]);
    }

    #[test]
    fn markers_and_digits_draw_where_asked() {
        let mut image = Image::new(20, 10, [0, 0, 0]);
        image.fill_circle(5.0, 5.0, 0.1, [1, 2, 3]);
        assert_eq!(image.get(5, 5), [1, 2, 3]);
        image.fill_square(15.0, 5.0, 2.0, [9, 9, 9], Some([4, 4, 4]));
        assert_eq!(image.get(13, 3), [4, 4, 4]);
        assert_eq!(image.get(14, 4), [9, 9, 9]);
        let mut text = Image::new(8, 5, [0, 0, 0]);
        text.draw_text(0, 0, 1, "17", [255, 255, 255]);
        assert_eq!(text.get(1, 0), [255, 255, 255]);
        assert_eq!(text.get(0, 0), [0, 0, 0]);
        assert_eq!(text.get(6, 1), [255, 255, 255]);
        assert!(text.to_ppm().starts_with(b"P6\n8 5\n255\n"));
    }
}
