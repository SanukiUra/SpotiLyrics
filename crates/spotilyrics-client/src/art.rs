use image::{RgbaImage, imageops};
use resvg::{tiny_skia, usvg};
use std::sync::LazyLock;

fn raster(svg: &str, width: u32, height: u32) -> RgbaImage {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).expect("built-in SVG");
    let mut pixmap = tiny_skia::Pixmap::new(width, height).unwrap();
    let transform = tiny_skia::Transform::from_scale(
        width as f32 / tree.size().width(),
        height as f32 / tree.size().height(),
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    RgbaImage::from_raw(width, height, pixmap.take()).unwrap()
}
pub fn icon(size: u32) -> RgbaImage {
    raster(include_str!("../../../assets/icon.svg"), size, size)
}
pub fn atlas(cover: &RgbaImage) -> RgbaImage {
    static BRAND: LazyLock<RgbaImage> = LazyLock::new(|| icon(96));
    let mut pixels = RgbaImage::new(1024, 1024);
    imageops::replace(&mut pixels, cover, 0, 0);
    // BlurredImageRenderer.CreateResizedImage: 30%, then two bicubic
    // passes at one fifth of that resolution and back. Keep the rest of
    // the atlas available to the unmodified artwork and player symbols.
    let down = imageops::resize(cover, 230, 230, imageops::FilterType::Nearest);
    let reduced = imageops::resize(&down, 46, 46, imageops::FilterType::CatmullRom);
    let filtered = imageops::resize(&reduced, 230, 230, imageops::FilterType::CatmullRom);
    imageops::replace(&mut pixels, &filtered, 772, 0);
    imageops::replace(&mut pixels, &*BRAND, 772, 240);
    pixels
}
pub static DEFAULT: LazyLock<RgbaImage> =
    LazyLock::new(|| atlas(&raster(include_str!("../../../assets/sea.svg"), 768, 768)));
