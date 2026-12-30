use anyhow::{Context, Result, ensure};
use gpui::RenderImage;
use image::{
    AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, RgbaImage,
    codecs::{
        gif::{GifDecoder, GifEncoder, Repeat},
        webp::WebPDecoder,
    },
    imageops::{self, FilterType},
};
use sonora::avatar::{MAX_BYTES, SIDE, valid_dimensions};
use std::{io::Cursor, path::Path, sync::Arc, time::Duration};

pub(crate) const FRAME: f32 = 244.;
pub(crate) const TREE_SERVER: f32 = 32.;
pub(crate) const TREE_MEMBER: f32 = 24.;
// A prefiltered 2x image keeps fine detail from aliasing when a large
// avatar is drawn in the tree.
pub(crate) const TREE_TEXTURE: u32 = (TREE_SERVER * 2.) as u32;

pub(crate) struct Picture {
    pub image: Arc<RenderImage>,
    pub tree: Option<Arc<RenderImage>>,
    ends: Vec<Duration>,
}

fn tree_texture(pixels: &RgbaImage, opaque: bool) -> RgbaImage {
    if opaque {
        return imageops::resize(pixels, TREE_TEXTURE, TREE_TEXTURE, FilterType::Lanczos3);
    }
    // Filter premultiplied colors so transparent corners don't create dark halos.
    let mut source = pixels.clone();
    for p in source.pixels_mut() {
        let alpha = u16::from(p[3]);
        if alpha != 255 {
            for c in &mut p.0[..3] {
                *c = ((u16::from(*c) * alpha + 127) / 255) as u8;
            }
        }
    }
    let mut small = imageops::resize(&source, TREE_TEXTURE, TREE_TEXTURE, FilterType::Lanczos3);
    for p in small.pixels_mut() {
        let alpha = u16::from(p[3]);
        if alpha != 0 && alpha != 255 {
            for c in &mut p.0[..3] {
                *c = ((u16::from(*c) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    small
}

impl Picture {
    pub(crate) fn animated(&self) -> bool {
        self.ends.len() > 1
    }
    pub(crate) fn index(&self, elapsed: Duration, tick: usize) -> usize {
        if !self.animated() {
            return 0;
        }
        let cycle = self.ends.last().unwrap().as_nanos();
        if cycle == 0 {
            // A GIF with no frame timings advances once per display refresh.
            return tick % self.ends.len();
        }
        let now = elapsed.as_nanos() % cycle;
        self.ends.partition_point(|end| end.as_nanos() <= now)
    }
}

pub(crate) struct Source {
    pub bytes: Arc<Vec<u8>>,
    pub preview: Picture,
    pub size: (u32, u32),
}

#[derive(Clone, Copy)]
pub(crate) struct Crop {
    pub x: f32,
    pub y: f32,
    pub zoom: f32,
}
impl Default for Crop {
    fn default() -> Self {
        Self {
            x: 0.5,
            y: 0.5,
            zoom: 1.,
        }
    }
}
impl Crop {
    pub(crate) fn side(self, (w, h): (u32, u32)) -> f32 {
        (w.min(h) as f32 / self.zoom).max(1.)
    }
    pub(crate) fn adjust(&mut self, size: (u32, u32), factor: f32, dx: f32, dy: f32) {
        let (w, h) = size;
        self.zoom = (self.zoom * factor).clamp(1., w.min(h) as f32);
        let side = self.side(size);
        let move_axis = |center: f32, delta: f32, total: u32| {
            let ratio = side / total as f32;
            (center - delta / FRAME * ratio).clamp(ratio / 2., 1. - ratio / 2.)
        };
        self.x = move_axis(self.x, dx, w);
        self.y = move_axis(self.y, dy, h);
    }
    fn pixels(self, src: &RgbaImage, output: u32, round: bool) -> RgbaImage {
        let (w, h) = src.dimensions();
        let side = self.side((w, h)).round() as u32;
        let start = |center: f32, n: u32| {
            ((center * n as f32 - side as f32 / 2.).round() as u32).min(n - side)
        };
        let area = imageops::crop_imm(src, start(self.x, w), start(self.y, h), side, side);
        let mut result = imageops::resize(&*area, output, output, FilterType::Triangle);
        if round {
            // Remove the actual color data outside the user's circular selection.
            let radius = output as f32 / 2.;
            for (x, y, pixel) in result.enumerate_pixels_mut() {
                let dx = x as f32 + 0.5 - radius;
                let dy = y as f32 + 0.5 - radius;
                if dx * dx + dy * dy > radius * radius {
                    pixel.0 = [0; 4];
                }
            }
        }
        result
    }
}

fn frames(data: &[u8], stored: bool) -> Result<image::Frames<'_>> {
    ensure!(
        !data.is_empty() && data.len() <= MAX_BYTES,
        "请选择 5 MB 以内的图片"
    );
    let cursor = Cursor::new(data);
    let format = image::guess_format(data).context("无法识别图片格式")?;
    // Check stored images before allocating pixels. Source files can be larger.
    let check = |dimensions| -> Result<()> {
        ensure!(!stored || valid_dimensions(dimensions), "头像尺寸无效");
        Ok(())
    };
    match format {
        ImageFormat::Gif => {
            let gif = GifDecoder::new(cursor)?;
            check(gif.dimensions())?;
            return Ok(gif.into_frames());
        }
        ImageFormat::WebP => {
            let webp = WebPDecoder::new(cursor)?;
            check(webp.dimensions())?;
            if webp.has_animation() {
                return Ok(webp.into_frames());
            }
            return still_frame(webp);
        }
        ImageFormat::Jpeg | ImageFormat::Png => (),
        _ => anyhow::bail!("请选择 PNG、JPG、WebP 或 GIF"),
    }
    let mut reader = ImageReader::with_format(cursor, format);
    reader.no_limits();
    let decoder = reader.into_decoder()?;
    check(decoder.dimensions())?;
    still_frame(decoder)
}

fn still_frame(mut decoder: impl ImageDecoder) -> Result<image::Frames<'static>> {
    let orientation = decoder.orientation().ok();
    let mut picture = DynamicImage::from_decoder(decoder)?;
    if let Some(value) = orientation {
        picture.apply_orientation(value);
    }
    Ok(image::Frames::new(Box::new(std::iter::once(Ok(
        Frame::new(picture.into_rgba8()),
    )))))
}

pub(crate) fn decode(data: &[u8], preview: bool) -> Result<(Picture, (u32, u32))> {
    let mut output = Vec::new();
    let mut tree = Vec::new();
    let mut ends = Vec::new();
    let mut duration = Duration::ZERO;
    let mut size = (0, 0);
    for frame in frames(data, !preview)? {
        let frame = frame?;
        let delay = frame.delay();
        let mut pixels = frame.into_buffer();
        size = pixels.dimensions();
        ensure!(size.0 > 0 && size.1 > 0, "图片为空");
        if !preview {
            ensure!(valid_dimensions(size), "头像尺寸无效");
        } else if size.0.max(size.1) > 1024 {
            let factor = 1024. / size.0.max(size.1) as f32;
            pixels = imageops::resize(
                &pixels,
                ((size.0 as f32 * factor).round() as u32).max(1),
                ((size.1 as f32 * factor).round() as u32).max(1),
                FilterType::Triangle,
            );
        }
        let mut opaque = true;
        for pixel in pixels.pixels_mut() {
            opaque &= pixel[3] == 255;
            pixel.0.swap(0, 2);
        }
        if !preview && size.0 > TREE_TEXTURE {
            tree.push(Frame::from_parts(
                tree_texture(&pixels, opaque),
                0,
                0,
                delay,
            ));
        }
        duration += Duration::from(delay);
        ends.push(duration);
        output.push(Frame::from_parts(pixels, 0, 0, delay));
    }
    ensure!(!output.is_empty(), "未找到图片帧");
    Ok((
        Picture {
            image: Arc::new(RenderImage::new(output)),
            tree: (!tree.is_empty()).then(|| Arc::new(RenderImage::new(tree))),
            ends,
        },
        size,
    ))
}

pub(crate) fn open(path: &Path) -> Result<Source> {
    ensure!(
        path.metadata()?.len() <= MAX_BYTES as u64,
        "请选择 5 MB 以内的图片"
    );
    let bytes = std::fs::read(path)?;
    let (preview, size) = decode(&bytes, true)?;
    Ok(Source {
        bytes: Arc::new(bytes),
        preview,
        size,
    })
}

// Reopen the original for export. Downsampled preview pixels never enter the upload.
pub(crate) fn export(
    data: &[u8],
    crop: Crop,
    size: (u32, u32),
    animated: bool,
    round: bool,
) -> Result<Vec<u8>> {
    let mut output = SIDE.min(crop.side(size).round() as u32);
    if !animated {
        let frame = frames(data, false)?.next().context("图片为空")??;
        let mut bytes = Cursor::new(Vec::new());
        crop.pixels(frame.buffer(), output, round)
            .write_to(&mut bytes, ImageFormat::Png)?;
        return Ok(bytes.into_inner());
    }
    // Full composited frames can be larger than a GIF using delta rectangles.
    // Reduce only the output dimensions, never omit frames or alter GIF delays.
    loop {
        let mut bytes = Vec::new();
        {
            let mut writer = GifEncoder::new_with_speed(&mut bytes, 15);
            writer.set_repeat(Repeat::Infinite)?;
            for frame in frames(data, false)? {
                let frame = frame?;
                let pixels = crop.pixels(frame.buffer(), output, round);
                writer.encode_frame(Frame::from_parts(pixels, 0, 0, frame.delay()))?;
            }
        }
        if bytes.len() <= MAX_BYTES {
            return Ok(bytes);
        }
        ensure!(output > 1, "裁剪后的 GIF 仍超过 5 MB");
        output = (output * 3 / 4).max(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Delay, Rgba};

    #[test]
    fn opaque_thumbnail_matches_alpha_filtered_pixels() {
        let pixels = RgbaImage::from_fn(SIDE, SIDE, |x, y| {
            Rgba([x as u8, y as u8, (x ^ y) as u8, 255])
        });
        assert_eq!(tree_texture(&pixels, true), tree_texture(&pixels, false));
    }

    #[test]
    fn crop_and_export_keep_visible_region_and_remove_private_corners() -> Result<()> {
        let pixels = RgbaImage::from_fn(80, 40, |x, y| Rgba([x as u8, y as u8, 255, 255]));
        let mut file = Cursor::new(Vec::new());
        pixels.write_to(&mut file, ImageFormat::Png)?;
        let data = file.into_inner();
        let (_, size) = decode(&data, true)?;
        let mut crop = Crop::default();
        crop.adjust(size, 2., -1000., 1000.);
        let server = export(&data, crop, size, false, false)?;
        let user = export(&data, crop, size, false, true)?;
        for b in [&server, &user] {
            sonora::avatar::validate(b)?;
        }
        let server = image::load_from_memory(&server)?.into_rgba8();
        let user = image::load_from_memory(&user)?.into_rgba8();
        assert_eq!(user.dimensions(), (20, 20));
        assert_eq!(server.get_pixel(0, 0).0, [60, 0, 255, 255]);
        assert_eq!(user.get_pixel(0, 0).0, [0; 4]);
        assert_eq!(user.get_pixel(10, 10).0, [70, 10, 255, 255]);
        Ok(())
    }

    #[test]
    fn large_crops_and_existing_avatars_have_filtered_tree_images() -> Result<()> {
        for side in [SIDE, SIDE + 1, 600] {
            let mut file = Cursor::new(Vec::new());
            RgbaImage::from_pixel(side, side, Rgba([255, 255, 255, 255]))
                .write_to(&mut file, ImageFormat::Png)?;
            assert_eq!(decode(file.get_ref(), false).is_ok(), side <= SIDE);
            let bytes = export(file.get_ref(), Crop::default(), (side, side), false, true)?;
            sonora::avatar::validate(&bytes)?;
            let (pic, size) = decode(&bytes, false)?;
            assert_eq!(size, (side.min(SIDE), side.min(SIDE)));
            let thumb = pic.tree.unwrap();
            let data = thumb.as_bytes(0).unwrap();
            assert_eq!(data.len(), (TREE_TEXTURE * TREE_TEXTURE * 4) as usize);
            assert!(
                data.as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[3] > 0 && p[3] < 255 && p[..3] == [255; 3])
            );
        }
        Ok(())
    }

    #[test]
    fn gif_crop_keeps_each_frame_and_original_delays() -> Result<()> {
        let mut input = vec![];
        {
            let mut gif = GifEncoder::new(&mut input);
            for (n, delay) in [10, 20, 170].into_iter().enumerate() {
                let img = RgbaImage::from_pixel(160, 80, Rgba([255, 0, n as u8, 255]));
                gif.encode_frame(Frame::from_parts(
                    img,
                    0,
                    0,
                    Delay::from_numer_denom_ms(delay, 1),
                ))?;
            }
        }
        let (preview, size) = decode(&input, true)?;
        assert_eq!(size, (160, 80));
        let data = export(&input, Crop::default(), size, preview.animated(), true)?;
        sonora::avatar::validate(&data)?;
        let (pic, size) = decode(&data, false)?;
        assert_eq!(size, (80, 80));
        assert_eq!(pic.image.frame_count(), 3);
        let tree = pic.tree.as_ref().unwrap();
        assert_eq!(tree.frame_count(), pic.image.frame_count());
        assert_eq!(
            [0, 9, 10, 29, 30, 199, 200].map(|ms| pic.index(Duration::from_millis(ms), 0)),
            [0, 0, 1, 1, 2, 2, 0]
        );
        for i in 0..3 {
            let raw = pic.image.as_bytes(i).unwrap();
            assert_eq!(raw[3], 0);
            assert_eq!(raw[(40 * 80 + 40) * 4], i as u8);
            assert_eq!(tree.delay(i), pic.image.delay(i));
            let width = TREE_TEXTURE as usize;
            assert_eq!(
                tree.as_bytes(i).unwrap()[(width / 2 * width + width / 2) * 4],
                i as u8
            );
        }
        Ok(())
    }

    #[test]
    fn source_formats_size_and_high_resolution() -> Result<()> {
        for format in [ImageFormat::WebP, ImageFormat::Png, ImageFormat::Jpeg] {
            let mut bytes = Cursor::new(vec![]);
            DynamicImage::new_rgb8(5000, 80).write_to(&mut bytes, format)?;
            let (_, size) = decode(bytes.get_ref(), true)?;
            assert_eq!(size, (5000, 80));
            assert!(decode(bytes.get_ref(), false).is_err());
            assert!(sonora::avatar::validate(bytes.get_ref()).is_err());
        }
        assert!(frames(&vec![0; MAX_BYTES + 1], false).is_err());
        assert!(frames(b"bad", false).is_err());
        Ok(())
    }
}
