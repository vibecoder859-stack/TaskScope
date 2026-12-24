//! Software rendering for the single egui viewport. Only the font/shape atlas
//! is used. A short strip of pixels stays hot in cache even on a 4K display.
use egui::{
    ColorImage, TexturesDelta,
    epaint::{ClippedPrimitive, Primitive, Vertex},
};
use std::sync::Arc;
use windows::Win32::{Foundation::HWND, Graphics::Gdi::*};
use winit::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};

const ROWS: usize = 64;
#[derive(Default)]
pub struct Painter {
    atlas: Arc<ColorImage>,
    pixels: Vec<u32>,
}

impl Painter {
    #[cfg(test)]
    pub(crate) fn check_frame(
        &mut self,
        frame: egui::FullOutput,
        ctx: &egui::Context,
        width: usize,
        height: usize,
    ) {
        let scale = frame.pixels_per_point;
        self.update(frame.textures_delta);
        let meshes = ctx.tessellate(frame.shapes, scale);
        self.pixels.resize(width * height, 0);
        self.strip(width, 0, height, scale, &meshes);
        let full = std::mem::take(&mut self.pixels);
        // Verify that the navigation background and the bright logo/text were painted.
        assert!(full.iter().filter(|&&p| p == 0x0d1117).count() > width * height / 20);
        assert!(full.iter().filter(|&&p| p == 0x5bdcc6).count() > 100);
        assert!(
            full.iter()
                .filter(|&&p| p & 0x00ff0000 > 0x00c00000)
                .count()
                > 100
        );
        self.pixels.resize(width * ROWS, 0);
        for y in (0..height).step_by(ROWS) {
            let rows = ROWS.min(height - y);
            self.strip(width, y, rows, scale, &meshes);
            assert!(
                self.pixels[..rows * width] == full[y * width..(y + rows) * width],
                "strip mismatch at row {y}, scale {scale}"
            );
        }
    }

    fn update(&mut self, mut delta: TexturesDelta) {
        for (id, changes) in delta.set.drain() {
            for change in changes {
                debug_assert_eq!(id, egui::TextureId::default());
                let egui::ImageData::Color(image) = change.image;
                if let Some([x, y]) = change.pos {
                    let dst = Arc::make_mut(&mut self.atlas);
                    let width = dst.width();
                    for (row, data) in image.pixels().chunks_exact(image.width()).enumerate() {
                        let start = (y + row) * width + x;
                        dst.pixels_mut()[start..start + data.len()].copy_from_slice(data);
                    }
                } else {
                    self.atlas = image;
                }
            }
        }
    }

    pub fn paint(
        &mut self,
        window: &Window,
        scale: f32,
        meshes: &[ClippedPrimitive],
        delta: TexturesDelta,
    ) {
        self.update(delta);
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        let hwnd = HWND(handle.hwnd.get() as _);
        let size = window.inner_size();
        let width = size.width as usize;
        if width == 0 || size.height == 0 {
            return;
        }
        self.pixels.resize(width * ROWS, 0);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biPlanes: 1,
                biBitCount: 32,
                biWidth: width as i32,
                ..Default::default()
            },
            ..Default::default()
        };
        // The native window outlives this synchronous presentation. GDI reads
        // exactly width * rows top-down BGRX pixels before returning.
        unsafe {
            let dc = GetDC(Some(hwnd));
            if dc.is_invalid() {
                return;
            }
            for y in (0..size.height as usize).step_by(ROWS) {
                let rows = ROWS.min(size.height as usize - y);
                self.strip(width, y, rows, scale, meshes);
                info.bmiHeader.biHeight = -(rows as i32);
                SetDIBitsToDevice(
                    dc,
                    0,
                    y as i32,
                    width as u32,
                    rows as u32,
                    0,
                    0,
                    0,
                    rows as u32,
                    self.pixels.as_ptr().cast(),
                    &info,
                    DIB_RGB_COLORS,
                );
            }
            ReleaseDC(Some(hwnd), dc);
        }
    }

    fn strip(
        &mut self,
        width: usize,
        y: usize,
        rows: usize,
        scale: f32,
        meshes: &[ClippedPrimitive],
    ) {
        self.pixels[..width * rows].fill(0x12161d);
        for primitive in meshes {
            let r = primitive.clip_rect;
            let top = y.max((r.top() * scale).round() as usize);
            let bottom = (y + rows).min((r.bottom() * scale).round() as usize);
            if top >= bottom {
                continue;
            }
            let left = (r.left() * scale).round() as usize;
            let right = width.min((r.right() * scale).round() as usize);
            if left >= right {
                continue;
            }
            let Primitive::Mesh(mesh) = &primitive.primitive else {
                continue;
            };
            let mut dst = Strip {
                pixels: &mut self.pixels,
                width,
                y,
                left,
                right,
                top,
                bottom,
                atlas: &self.atlas,
            };
            let mut indices = &mesh.indices[..];
            while indices.len() >= 3 {
                let mut tri = [0, 1, 2].map(|i| mesh.vertices[indices[i] as usize]);
                // Most triangles are pairs forming pixel-aligned glyphs.
                if indices.len() >= 6 && indices[3] == indices[2] && indices[4] == indices[1] {
                    let [a, b, c] = tri;
                    let d = mesh.vertices[indices[5] as usize];
                    if a.pos.y == b.pos.y
                        && a.pos.x == c.pos.x
                        && b.pos.x == d.pos.x
                        && c.pos.y == d.pos.y
                        && a.color == b.color
                        && a.color == c.color
                        && a.color == d.color
                        && a.uv.y == b.uv.y
                        && a.uv.x == c.uv.x
                        && b.uv.x == d.uv.x
                        && c.uv.y == d.uv.y
                        && a.pos.x < d.pos.x
                        && a.pos.y < d.pos.y
                        && dst.glyph(a, d, scale)
                    {
                        indices = &indices[6..];
                        continue;
                    }
                }
                indices = &indices[3..];
                if tri.iter().all(|v| v.pos.y * scale <= top as f32)
                    || tri.iter().all(|v| v.pos.y * scale >= bottom as f32)
                {
                    continue;
                }
                for v in &mut tri {
                    v.pos *= scale;
                }
                dst.triangle(tri);
            }
        }
    }
}

// egui uses premultiplied sRGBA. Round division by 255 to nearest.
#[inline]
fn mul(a: u8, b: u8) -> u8 {
    ((a as u32 * b as u32 + 127) / 255) as u8
}

#[inline]
fn blend(pixel: &mut u32, [r, g, b, a]: [u8; 4]) {
    let [db, dg, dr, _] = pixel.to_le_bytes();
    let inv = 255 - a;
    *pixel = u32::from_le_bytes([
        b.saturating_add(mul(db, inv)),
        g.saturating_add(mul(dg, inv)),
        r.saturating_add(mul(dr, inv)),
        0,
    ]);
}

struct Strip<'a> {
    pixels: &'a mut [u32],
    width: usize,
    y: usize,
    left: usize,
    right: usize,
    top: usize,
    bottom: usize,
    atlas: &'a ColorImage,
}

fn edge(x: f32) -> usize {
    (x - 0.5).ceil() as usize
}

impl Strip<'_> {
    fn glyph(&mut self, a: Vertex, d: Vertex, scale: f32) -> bool {
        let y = a.pos.y * scale;
        let y2 = d.pos.y * scale;
        if y2 <= self.top as f32 || y >= self.bottom as f32 {
            return true;
        }
        let x = a.pos.x * scale;
        let x2 = d.pos.x * scale;
        let u = a.uv.x * self.atlas.width() as f32;
        let v = a.uv.y * self.atlas.height() as f32;
        // Scaled atlas discs and subpixel quads need filtered sampling.
        if (x - x.round()).abs() > 0.001
            || (y - y.round()).abs() > 0.001
            || ((d.uv.x - a.uv.x) * self.atlas.width() as f32 - (x2 - x)).abs() > 0.001
            || ((d.uv.y - a.uv.y) * self.atlas.height() as f32 - (y2 - y)).abs() > 0.001
        {
            return false;
        }
        let start = self.left.max(edge(x));
        let end = self.right.min(edge(x2));
        if start >= end {
            return true;
        }
        let sx = (u.round() + start as f32 - x.round()) as usize;
        if sx + end - start > self.atlas.width()
            || (v.round() + self.bottom.min(edge(y2)) as f32 - y.round()) as usize
                > self.atlas.height()
        {
            return false;
        }
        let color = a.color.to_array();
        for row in self.top.max(edge(y))..self.bottom.min(edge(y2)) {
            let sy = (v.round() + row as f32 - y.round()) as usize;
            let src = sy * self.atlas.width() + sx;
            let off = (row - self.y) * self.width + start;
            let len = end - start;
            let tex = &self.atlas.pixels()[src..src + len];
            for (dst, t) in self.pixels[off..off + len].iter_mut().zip(tex) {
                if t.a() != 0 {
                    let rgba = t.to_array();
                    blend(dst, std::array::from_fn(|i| mul(color[i], rgba[i])));
                }
            }
        }
        true
    }

    // Intersect edges in a consistent order so adjacent triangles share
    // exactly one boundary, including when clipped across two strips.
    fn triangle(&mut self, mut tri: [Vertex; 3]) {
        tri.sort_unstable_by(|a, b| a.pos.y.total_cmp(&b.pos.y));
        let [a, b, c] = tri;
        let start = self.top.max(edge(a.pos.y));
        let end = self.bottom.min(edge(c.pos.y));
        if start >= end {
            return;
        }
        let ab = b.pos - a.pos;
        let ac = c.pos - a.pos;
        let det = ab.x * ac.y - ac.x * ab.y;
        if det == 0. {
            return;
        }
        let flat = a.color == b.color && a.color == c.color;
        let textured = tri.iter().any(|v| v.uv != egui::epaint::WHITE_UV);
        let colors = tri.map(|v| v.color.to_array().map(f32::from));
        let intersection = |a: Vertex, b: Vertex, y: f32| {
            a.pos.x + (y - a.pos.y) * (b.pos.x - a.pos.x) / (b.pos.y - a.pos.y)
        };
        for row in start..end {
            let y = row as f32 + 0.5;
            let l = intersection(a, c, y);
            let r = if y < b.pos.y {
                intersection(a, b, y)
            } else {
                intersection(b, c, y)
            };
            let x = self.left.max(edge(l.min(r)));
            let x2 = self.right.min(edge(l.max(r)));
            if x >= x2 {
                continue;
            }
            let base = (row - self.y) * self.width;
            let span = &mut self.pixels[base + x..base + x2];
            if flat && !textured {
                let [r, g, b, alpha] = a.color.to_array();
                if alpha == 255 {
                    span.fill(u32::from_le_bytes([b, g, r, 0]));
                } else {
                    for dst in span {
                        blend(dst, a.color.to_array());
                    }
                }
                continue;
            }
            let dy = y - a.pos.y;
            for (i, dst) in span.iter_mut().enumerate() {
                let dx = (x + i) as f32 + 0.5 - a.pos.x;
                let s = (dx * ac.y - dy * ac.x) / det;
                let t = (dy * ab.x - dx * ab.y) / det;
                let mut color = if flat {
                    a.color.to_array()
                } else {
                    std::array::from_fn(|k| {
                        (colors[0][k] * (1. - s - t) + colors[1][k] * s + colors[2][k] * t + 0.5)
                            as u8
                    })
                };
                if textured {
                    let uv = a.uv + (b.uv - a.uv) * s + (c.uv - a.uv) * t;
                    let tex = sample(self.atlas, uv);
                    color = std::array::from_fn(|k| mul(color[k], tex[k]));
                }
                blend(dst, color);
            }
        }
    }
}

fn sample(atlas: &ColorImage, uv: egui::Pos2) -> [u8; 4] {
    let [w, h] = atlas.resolution();
    let u = (uv.x * w as f32 - 0.5).clamp(0., (w - 1) as f32);
    let v = (uv.y * h as f32 - 0.5).clamp(0., (h - 1) as f32);
    let (x, y) = (u as usize, v as usize);
    let read = |x: usize, y: usize| {
        atlas.pixels()[y.min(h - 1) * w + x.min(w - 1)]
            .to_array()
            .map(f32::from)
    };
    let [a, b, c, d] = [
        read(x, y),
        read(x + 1, y),
        read(x, y + 1),
        read(x + 1, y + 1),
    ];
    let (u, v) = (u - x as f32, v - y as f32);
    std::array::from_fn(|k| {
        ((a[k] * (1. - u) + b[k] * u) * (1. - v) + (c[k] * (1. - u) + d[k] * u) * v + 0.5) as u8
    })
}
