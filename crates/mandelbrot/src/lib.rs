//! Mandelbrot rendering: viewport -> escape iterations -> RGBA -> PNG -> data URI. Pure compute.

use base64::Engine as _;
use rayon::prelude::*;

/// A region to render: world-space center, `scale` (world units per pixel), pixel size, iteration ceiling.
pub struct Viewport {
    pub cx: f64,
    pub cy: f64,
    pub scale: f64,
    pub width: u32,
    pub height: u32,
    pub max_iter: u32,
}

/// Escape-time iteration count for `c = (cx, cy)`; returns `max_iter` for points in the set.
#[inline]
pub fn escape(cx: f64, cy: f64, max_iter: u32) -> u32 {
    let (mut zx, mut zy) = (0.0f64, 0.0f64);
    for i in 0..max_iter {
        if zx * zx + zy * zy > 4.0 {
            return i;
        }
        let xt = zx * zx - zy * zy + cx;
        zy = 2.0 * zx * zy + cy;
        zx = xt;
    }
    max_iter
}

/// Render to row-major RGBA bytes (`width * height * 4`). Rows render in parallel.
pub fn render_rgba(vp: &Viewport) -> Vec<u8> {
    let (w, h) = (vp.width as usize, vp.height as usize);
    let (half_w, half_h) = (vp.width as f64 / 2.0, vp.height as f64 / 2.0);
    let mut buf = vec![0u8; w * h * 4];
    buf.par_chunks_mut(w * 4).enumerate().for_each(|(py, row)| {
        let wy = vp.cy + (py as f64 - half_h) * vp.scale;
        for px in 0..w {
            let wx = vp.cx + (px as f64 - half_w) * vp.scale;
            let (r, g, b) = color(escape(wx, wy, vp.max_iter), vp.max_iter);
            let o = px * 4;
            row[o] = r;
            row[o + 1] = g;
            row[o + 2] = b;
            row[o + 3] = 255;
        }
    });
    buf
}

/// Encode row-major RGBA bytes as a PNG.
pub fn encode_png(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("png header");
    writer.write_image_data(rgba).expect("png data");
    writer.finish().expect("png finish");
    out
}

/// Render straight to a `data:image/png;base64,...` URI.
pub fn render_data_uri(vp: &Viewport) -> String {
    let png = encode_png(&render_rgba(vp), vp.width, vp.height);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
    format!("data:image/png;base64,{b64}")
}

/// Cyclic cosine palette keyed to iteration count (in-set -> black), RGB-phase-offset for a full sweep.
#[inline]
fn color(i: u32, max_iter: u32) -> (u8, u8, u8) {
    if i >= max_iter {
        return (0, 0, 0);
    }
    let t = i as f64;
    let chan = |phase: f64| {
        let v = 0.5 + 0.5 * (std::f64::consts::TAU * (0.02 * t + phase)).cos();
        (v * 255.0).clamp(0.0, 255.0) as u8
    };
    (chan(0.0), chan(0.33), chan(0.67))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vp() -> Viewport {
        Viewport {
            cx: -0.5,
            cy: 0.0,
            scale: 0.005,
            width: 32,
            height: 24,
            max_iter: 200,
        }
    }

    #[test]
    fn origin_is_in_the_set() {
        assert_eq!(escape(0.0, 0.0, 200), 200);
    }

    #[test]
    fn far_point_escapes_immediately() {
        assert!(escape(2.0, 2.0, 200) <= 1);
    }

    #[test]
    fn render_produces_rgba_for_every_pixel() {
        let v = vp();
        assert_eq!(render_rgba(&v).len(), (v.width * v.height * 4) as usize);
    }

    #[test]
    fn render_is_deterministic() {
        assert_eq!(render_rgba(&vp()), render_rgba(&vp()));
    }

    #[test]
    fn png_has_signature() {
        let v = vp();
        let png = encode_png(&render_rgba(&v), v.width, v.height);
        assert_eq!(&png[..8], &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
    }

    #[test]
    fn data_uri_is_a_png_data_uri() {
        assert!(render_data_uri(&vp()).starts_with("data:image/png;base64,"));
    }
}
