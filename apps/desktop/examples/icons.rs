//! Export native icon sizes from the same vector as the desktop window.
use image::{
    ExtendedColorType, RgbaImage,
    codecs::ico::{IcoEncoder, IcoFrame},
};
use std::{
    env,
    fs::{self, File},
    path::PathBuf,
};

fn icon(size: u32) -> RgbaImage {
    let mut pixels = spotilyrics_client::art::icon(size);
    // tiny-skia returns premultiplied pixels. PNG stores straight alpha.
    for p in pixels.pixels_mut() {
        let a = u32::from(p.0[3]);
        if a > 0 && a < 255 {
            for c in &mut p.0[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    pixels
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(env::args_os().nth(1).expect("output directory"));
    let set = dir.join("SpotiLyrics.iconset");
    fs::create_dir_all(&set)?;
    for size in [16, 32, 128, 256, 512] {
        let base = format!("icon_{size}x{size}");
        icon(size).save(set.join(format!("{base}.png")))?;
        icon(size * 2).save(set.join(format!("{base}@2x.png")))?;
    }
    let frames = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
        .map(|size| IcoFrame::as_png(icon(size).as_raw(), size, size, ExtendedColorType::Rgba8))
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
    let file = File::create(dir.join("spotilyrics.ico"))?;
    IcoEncoder::new(file).encode_images(&frames)?;
    Ok(())
}
