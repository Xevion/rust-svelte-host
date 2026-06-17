use mandelbrot::{encode_png, render_rgba, Viewport};

fn main() {
    let vp = Viewport {
        cx: -0.75,
        cy: 0.0,
        scale: 3.5 / 1000.0,
        width: 1000,
        height: 700,
        max_iter: 500,
    };
    let png = encode_png(&render_rgba(&vp), vp.width, vp.height);
    std::fs::write("/tmp/mandelbrot-preview.png", &png).unwrap();
    println!("wrote /tmp/mandelbrot-preview.png ({} bytes)", png.len());
}
