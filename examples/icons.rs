//! Rebuild the two Windows icons and their embedded UI images with
//! cargo run --release --locked --example icons
use resvg::{tiny_skia, usvg};
use std::fs;

// Include exact pixel sizes for a 24 px caption and 48 px About view at
// common Windows display scales. An ICO directory stores 256 as zero.
const SIZES: &[u32] = &[
    16, 20, 24, 28, 30, 32, 36, 40, 42, 44, 48, 54, 55, 56, 60, 64, 66, 72, 77, 84, 88, 96, 108,
    120, 128, 144, 168, 192, 256,
];

fn raster(tree: &usvg::Tree, size: u32) -> Vec<u8> {
    // Average premultiplied subpixels so curved edges stay smooth on both
    // light and dark surfaces, including at small non-integer DPI scales.
    const SS: u32 = 6;
    let side = size * SS;
    let mut source = tiny_skia::Pixmap::new(side, side).unwrap();
    let scale = side as f32 / tree.size().width();
    resvg::render(
        tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut source.as_mut(),
    );
    let mut output = tiny_skia::Pixmap::new(size, size).unwrap();
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0u32; 4];
            for dy in 0..SS {
                let i = (((y * SS + dy) * side + x * SS) * 4) as usize;
                for rgba in source.data()[i..i + (4 * SS) as usize].as_chunks::<4>().0 {
                    for (n, &v) in sum.iter_mut().zip(rgba) {
                        *n += u32::from(v);
                    }
                }
            }
            let i = ((y * size + x) * 4) as usize;
            let samples = SS * SS;
            output.data_mut()[i..i + 4]
                .copy_from_slice(&sum.map(|v| ((v + samples / 2) / samples) as u8));
        }
    }
    output.encode_png().unwrap()
}

fn main() {
    let client = include_str!("../assets/sonora.svg");
    let server = client
        .replace("#269fff", "#22c6aa")
        .replace("#425ff5", "#079e94")
        .replace("#5937d8", "#046c7d")
        .replace("#bafaff", "#deffde")
        .replace("#5deedc", "#91ffcd");
    for (name, svg) in [("client", client), ("server", &server)] {
        let tree = usvg::Tree::from_str(svg, &Default::default()).unwrap();
        let mut header = vec![0, 0, 1, 0, SIZES.len() as u8, 0];
        let mut payload = Vec::new();
        for &size in SIZES {
            let png = raster(&tree, size);
            header.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
            header.extend((png.len() as u32).to_le_bytes());
            header.extend(((6 + 16 * SIZES.len() + payload.len()) as u32).to_le_bytes());
            payload.extend(png);
        }
        header.extend(payload);
        let path = format!("assets/{name}.ico");
        if fs::read(&path).ok().as_ref() != Some(&header) {
            fs::write(path, header).unwrap();
        }
    }
}
