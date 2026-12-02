use crate::project::Project;
use anyhow::{Result, ensure};
use image::{RgbImage, imageops::FilterType};

pub fn create(p: &Project, template: &[u8], icon: &RgbImage, retroarch: bool) -> Result<Vec<u8>> {
    ensure!(
        template.len() == 0x36c0 && template.starts_with(b"SMDH"),
        "Invalid SMDH template"
    );
    let mut out = template.to_vec();
    for lang in 0..16 {
        let start = 8 + lang * 512;
        utf16(&mut out[start..start + 128], &p.short_title)?;
        utf16(&mut out[start + 128..start + 384], &p.long_title)?;
        utf16(&mut out[start + 384..start + 512], &p.publisher)?;
    }
    out[0x2008..0x2018].fill(0x20);
    out[0x2018..0x201c].copy_from_slice(&0x7fff_ffffu32.to_le_bytes());
    let flags = 0x85u32
        | if p.auto_save { 0x10 } else { 0 }
        | if p.show_activity { 0x100 } else { 0 }
        | if retroarch { 0x400 } else { 0 };
    out[0x2028..0x202c].copy_from_slice(&flags.to_le_bytes());
    for (size, offset) in [(24u32, 0x2040), (48, 0x24c0)] {
        let img = image::imageops::resize(icon, size, size, FilterType::Lanczos3);
        let tiled = rgb565(&img);
        out[offset..offset + tiled.len()].copy_from_slice(&tiled);
    }
    Ok(out)
}
fn utf16(out: &mut [u8], text: &str) -> Result<()> {
    let units: Vec<_> = text.replace("\r\n", "\n").trim().encode_utf16().collect();
    ensure!(units.len() * 2 < out.len(), "Title text exceeds SMDH field");
    out.fill(0);
    for (i, c) in units.iter().enumerate() {
        out[i * 2..i * 2 + 2].copy_from_slice(&c.to_le_bytes());
    }
    Ok(())
}
/// PICA200 tiles use Morton order within each 8×8 block.
pub fn rgb565(image: &RgbImage) -> Vec<u8> {
    let mut data = vec![0; image.width() as usize * image.height() as usize * 2];
    for y in 0..image.height() {
        for x in 0..image.width() {
            let p = image.get_pixel(x, y).0;
            let v = ((p[0] as u16 >> 3) << 11) | ((p[1] as u16 >> 2) << 5) | (p[2] as u16 >> 3);
            let tile = (y / 8) * (image.width() / 8) + x / 8;
            let (xx, yy) = (x % 8, y % 8);
            let morton = (xx & 1)
                | ((yy & 1) << 1)
                | ((xx & 2) << 1)
                | ((yy & 2) << 2)
                | ((xx & 4) << 2)
                | ((yy & 4) << 3);
            let offset = ((tile * 64 + morton) * 2) as usize;
            data[offset..offset + 2].copy_from_slice(&v.to_le_bytes());
        }
    }
    data
}
