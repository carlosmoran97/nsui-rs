use anyhow::{Context, Result};
use image::{
    Rgb, RgbImage,
    imageops::{self, FilterType},
};
use std::path::Path;

pub fn load(path: &Path) -> Result<RgbImage> {
    let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let rgba = reader
        .decode()
        .with_context(|| format!("Decode image {}", path.display()))?
        .to_rgba8();
    Ok(RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let p = rgba.get_pixel(x, y).0;
        let a = p[3] as u32;
        Rgb([
            ((p[0] as u32 * a + 20 * (255 - a)) / 255) as u8,
            ((p[1] as u32 * a + 24 * (255 - a)) / 255) as u8,
            ((p[2] as u32 * a + 36 * (255 - a)) / 255) as u8,
        ])
    }))
}
pub fn fit(img: &RgbImage, w: u32, h: u32) -> RgbImage {
    let resized = image::DynamicImage::ImageRgb8(img.clone())
        .resize(w, h, FilterType::Lanczos3)
        .to_rgb8();
    let mut out = RgbImage::from_pixel(w, h, Rgb([20, 24, 36]));
    imageops::overlay(
        &mut out,
        &resized,
        ((w - resized.width()) / 2) as i64,
        ((h - resized.height()) / 2) as i64,
    );
    out
}
pub fn default_banner(title: &str, platform: &str) -> RgbImage {
    let mut img = RgbImage::from_fn(256, 128, |x, y| {
        Rgb([22 + (x / 12) as u8, 28 + (y / 8) as u8, 48 + (x / 16) as u8])
    });
    let font = fontdue::Font::from_bytes(
        include_bytes!("../assets/fonts/Hack-Regular.ttf") as &[u8],
        fontdue::FontSettings::default(),
    )
    .expect("Bundled font");
    draw(
        &mut img,
        &font,
        &platform.to_uppercase(),
        12.,
        16,
        17,
        [120, 209, 255],
    );
    let chars: Vec<_> = title.chars().collect();
    for (i, line) in chars.chunks(23).take(3).enumerate() {
        draw(
            &mut img,
            &font,
            &line.iter().collect::<String>(),
            16.,
            16,
            46 + i as u32 * 21,
            [241, 246, 255],
        );
    }
    img
}
fn draw(
    img: &mut RgbImage,
    font: &fontdue::Font,
    s: &str,
    size: f32,
    x: u32,
    y: u32,
    color: [u8; 3],
) {
    let mut x = x as i32;
    for c in s.chars() {
        let (m, pixels) = font.rasterize(c, size);
        for yy in 0..m.height {
            for xx in 0..m.width {
                let px = x + m.xmin + xx as i32;
                let py = y as i32 + (size as i32 - m.height as i32 - m.ymin) + yy as i32;
                if px >= 0 && py >= 0 && px < (img.width() as i32) && py < (img.height() as i32) {
                    let a = pixels[yy * m.width + xx] as u32;
                    let old = img.get_pixel(px as u32, py as u32).0;
                    img.put_pixel(
                        px as u32,
                        py as u32,
                        Rgb(std::array::from_fn(|n| {
                            ((color[n] as u32 * a + old[n] as u32 * (255 - a)) / 255) as u8
                        })),
                    );
                }
            }
        }
        x += m.advance_width.round() as i32;
    }
}
pub fn bottom(img: &RgbImage) -> Vec<u8> {
    let img = fit(img, 320, 240);
    let mut bytes = Vec::with_capacity(320 * 240 * 3);
    // ImageMagick: swap R/B and rotate 90° clockwise, matching the 3DS framebuffer.
    for x in 0..320 {
        for y in (0..240).rev() {
            let p = img.get_pixel(x, y).0;
            bytes.extend_from_slice(&[p[2], p[1], p[0]]);
        }
    }
    bytes
}
