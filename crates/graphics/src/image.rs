// Image decoding for Titos (replaces MuPDF's image and SVG documents).
//
// Used for: images inside EPUBs, cover previews, thumbnails and the SVG icons.
//
// Dimensions are expressed in points, like MuPDF did, so that the HTML engine
// keeps its sizing logic:
// - raster images: one image pixel is one CSS pixel, i.e. 72/96 pt;
// - SVG: one user unit is one point.

use std::fs;
use std::io::Cursor;
use std::path::Path;
use image::{DynamicImage, RgbaImage};
use image::imageops::{self, FilterType};
use resvg::{tiny_skia, usvg};
use crate::framebuffer::Pixmap;

const PT_PER_CSS_PX: f32 = 72.0 / 96.0;

/// Largest width or height of a picture decoded, in pixels.
const MAX_DIMENSION: u32 = 8192;
/// Most memory a decoder may allocate for one picture: the Kindle has 512 MB in all, and
/// `image`'s default (512 MiB) would let one huge or forged picture take it.
const MAX_ALLOC: u64 = 96 * 1024 * 1024;

/// Decodes a raster picture within `MAX_DIMENSION` and `MAX_ALLOC`: bigger ones are an error.
fn decode_limited(buf: &[u8]) -> image::ImageResult<DynamicImage> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_ALLOC);
    let mut reader = image::ImageReader::new(Cursor::new(buf)).with_guessed_format()?;
    reader.limits(limits);
    reader.decode()
}

pub enum Image {
    Raster(DynamicImage),
    Svg(usvg::Tree),
}

fn looks_like_svg(path: &str, buf: &[u8]) -> bool {
    let lower = path.to_lowercase();
    if lower.ends_with(".svg") || lower.ends_with(".svgz") {
        return true;
    }
    let head = &buf[..buf.len().min(256)];
    let head = String::from_utf8_lossy(head);
    let head = head.trim_start_matches('\u{feff}').trim_start();
    head.starts_with("<svg") || (head.starts_with("<?xml") && head.contains("<svg"))
}

impl Image {
    pub fn from_memory(path: &str, buf: &[u8]) -> Option<Image> {
        if looks_like_svg(path, buf) {
            usvg::Tree::from_data(buf, &usvg::Options::default())
                .map_err(|e| eprintln!("Can't parse SVG {}: {:#}.", path, e))
                .ok()
                .map(Image::Svg)
        } else {
            decode_limited(buf)
                .map_err(|e| eprintln!("Can't decode image {}: {:#}.", path, e))
                .ok()
                .map(Image::Raster)
        }
    }

    // For a gray screen: a JPEG decoded straight to luma (no chroma upsampling nor color
    // conversion, as `thumbnail_gray`), any other picture as `from_memory`.
    pub fn gray_from_memory(path: &str, buf: &[u8]) -> Option<Image> {
        jpeg_luma(buf).map(|luma| Image::Raster(DynamicImage::ImageLuma8(luma)))
                      .or_else(|| Image::from_memory(path, buf))
    }

    // Size in points, without decoding raster images: only their header is read.
    // Laying out a chapter needs the size of every image in it, and decoding a
    // photo just for that takes up to a second on the Kindle.
    pub fn dims_from_memory(path: &str, buf: &[u8]) -> Option<(f32, f32)> {
        if looks_like_svg(path, buf) {
            return Image::from_memory(path, buf).map(|img| img.dims());
        }
        image::ImageReader::new(Cursor::new(buf))
            .with_guessed_format().ok()?
            .into_dimensions()
            .map_err(|e| eprintln!("Can't read the size of {}: {:#}.", path, e))
            .ok()
            .map(|(w, h)| (w as f32 * PT_PER_CSS_PX, h as f32 * PT_PER_CSS_PX))
    }

    pub fn open<P: AsRef<Path>>(path: P) -> Option<Image> {
        let buf = fs::read(path.as_ref()).ok()?;
        Image::from_memory(&path.as_ref().to_string_lossy(), &buf)
    }

    // Size in points.
    pub fn dims(&self) -> (f32, f32) {
        match self {
            Image::Raster(img) => (img.width() as f32 * PT_PER_CSS_PX,
                                   img.height() as f32 * PT_PER_CSS_PX),
            Image::Svg(tree) => (tree.size().width(), tree.size().height()),
        }
    }

    // Render at `scale` (pixels per point) on a white background.
    // `samples` is 1 (gray) or 3 (RGB).
    pub fn pixmap(&self, scale: f32, samples: usize) -> Option<Pixmap> {
        let (w, h) = self.dims();
        let width = ((w * scale).round() as u32).max(1);
        let height = ((h * scale).round() as u32).max(1);

        // Gray output from an opaque picture (most photos): convert first, then
        // resize a single channel instead of four.
        if let Image::Raster(img) = self {
            if samples < 3 && !img.color().has_alpha() {
                let luma = to_gray(img);
                let data = if luma.dimensions() == (width, height) {
                    luma.into_raw()
                } else {
                    resize_gray(luma, width, height)
                };
                return Some(Pixmap { width, height, samples: 1, data });
            }
        }

        let rgba = match self {
            Image::Raster(img) => {
                let rgba = img.to_rgba8();
                if rgba.dimensions() == (width, height) {
                    rgba
                } else {
                    imageops::resize(&rgba, width, height, FilterType::Triangle)
                }
            },
            Image::Svg(tree) => {
                let mut canvas = tiny_skia::Pixmap::new(width, height)?;
                canvas.fill(tiny_skia::Color::WHITE);
                let size = tree.size();
                let transform = tiny_skia::Transform::from_scale(width as f32 / size.width(),
                                                                 height as f32 / size.height());
                resvg::render(tree, transform, &mut canvas.as_mut());
                // Opaque, so premultiplied == straight alpha.
                RgbaImage::from_raw(width, height, canvas.take())?
            },
        };

        Some(to_pixmap(&rgba, samples))
    }

    /// `pixmap`, with the picture's opacity per pixel when it has transparent parts (None
    /// when it's opaque), the colors not blended with anything: to draw it over a background
    /// that isn't white (a logo on a dark banner).
    pub fn pixmap_alpha(&self, scale: f32, samples: usize) -> Option<(Pixmap, Option<Vec<u8>>)> {
        let (w, h) = self.dims();
        self.pixmap_alpha_sized(((w * scale).round() as u32).max(1), ((h * scale).round() as u32).max(1), samples)
    }

    /// `pixmap_alpha` at `width`×`height` pixels (stretched, if that isn't the picture's shape:
    /// the page asked for it, `object-fit: fill`).
    pub fn pixmap_alpha_sized(&self, width: u32, height: u32, samples: usize) -> Option<(Pixmap, Option<Vec<u8>>)> {
        let (width, height) = (width.max(1), height.max(1));
        let rgba = match self {
            Image::Raster(img) if samples < 3 => {
                if !img.color().has_alpha() {
                    let luma = to_gray(img);
                    let data = if luma.dimensions() == (width, height) { luma.into_raw() } else { resize_gray(luma, width, height) };
                    return Some((Pixmap { width, height, samples: 1, data }, None));
                }
                // Gray and opacity, resized as two channels in integers (many pictures of the
                // web are RGBA and opaque all over: one channel then).
                let la = img.to_luma_alpha8();
                let (sw, sh) = la.dimensions();
                let raw = la.into_raw();
                if raw.chunks_exact(2).all(|p| p[1] == 255) {
                    let luma = image::GrayImage::from_raw(sw, sh, raw.chunks_exact(2).map(|p| p[0]).collect())?;
                    let data = if (sw, sh) == (width, height) { luma.into_raw() } else { resize_gray(luma, width, height) };
                    return Some((Pixmap { width, height, samples: 1, data }, None));
                }
                let raw = if (sw, sh) == (width, height) { raw } else { resize_gray_alpha(raw, sw, sh, width, height)? };
                let (data, alpha): (Vec<u8>, Vec<u8>) = raw.chunks_exact(2).map(|p| (p[0], p[1])).unzip();
                let alpha = (!alpha.iter().all(|&a| a == 255)).then_some(alpha);
                return Some((Pixmap { width, height, samples: 1, data }, alpha));
            },
            Image::Raster(img) => {
                let rgba = img.to_rgba8();
                if rgba.dimensions() == (width, height) {
                    rgba
                } else {
                    imageops::resize(&rgba, width, height, FilterType::Triangle)
                }
            },
            Image::Svg(tree) => {
                let mut canvas = tiny_skia::Pixmap::new(width, height)?;
                let size = tree.size();
                let transform = tiny_skia::Transform::from_scale(width as f32 / size.width(),
                                                                 height as f32 / size.height());
                resvg::render(tree, transform, &mut canvas.as_mut());
                // Premultiplied: back to straight colors.
                let mut data = canvas.take();
                for p in data.chunks_exact_mut(4) {
                    let a = p[3] as u32;
                    if a > 0 && a < 255 {
                        for c in &mut p[..3] {
                            *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                        }
                    }
                }
                RgbaImage::from_raw(width, height, data)?
            },
        };
        let alpha: Vec<u8> = rgba.pixels().map(|p| p.0[3]).collect();
        if alpha.iter().all(|&a| a == 255) {
            return Some((to_pixmap(&rgba, samples), None));
        }
        let mut opaque = rgba;
        for p in opaque.pixels_mut() {
            p.0[3] = 255;
        }
        Some((to_pixmap(&opaque, samples), Some(alpha)))
    }
}

/// Resizes gray-and-opacity pixels (`[gray, alpha]` pairs), the gray weighted by the opacity.
fn resize_gray_alpha(raw: Vec<u8>, src_width: u32, src_height: u32, width: u32, height: u32) -> Option<Vec<u8>> {
    use fast_image_resize::{images::Image as FirImage, FilterType as FirFilter, PixelType, ResizeAlg, ResizeOptions, Resizer};
    let src = FirImage::from_vec_u8(src_width, src_height, raw, PixelType::U8x2).ok()?;
    let mut dst = FirImage::new(width, height, PixelType::U8x2);
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FirFilter::Bilinear));
    Resizer::new().resize(&src, &mut dst, &options).map_err(|e| eprintln!("Can't resize image: {}.", e)).ok()?;
    Some(dst.into_vec())
}

// Rec. 601 luma in integer arithmetic for the common cases (`to_luma8` works in
// floating point and is slow on the Kindle), the generic conversion otherwise.
fn to_gray(img: &DynamicImage) -> image::GrayImage {
    match img {
        DynamicImage::ImageLuma8(luma) => luma.clone(),
        DynamicImage::ImageRgb8(rgb) => {
            let (width, height) = rgb.dimensions();
            let data = rgb.as_raw().chunks_exact(3)
                          .map(|p| ((77 * p[0] as u32 + 150 * p[1] as u32 + 29 * p[2] as u32 + 128) >> 8) as u8)
                          .collect();
            image::GrayImage::from_raw(width, height, data).unwrap_or_else(|| img.to_luma8())
        },
        _ => img.to_luma8(),
    }
}

// Bilinear resize of a gray image. `imageops::resize` works in floating point
// and takes ~0.8 s for a photo on the Kindle's Cortex-A7, this is several times faster.
fn resize_gray(luma: image::GrayImage, width: u32, height: u32) -> Vec<u8> {
    use fast_image_resize::{images::Image as FirImage, FilterType as FirFilter, PixelType, ResizeAlg, ResizeOptions, Resizer};
    let (src_width, src_height) = luma.dimensions();
    let resized = FirImage::from_vec_u8(src_width, src_height, luma.into_raw(), PixelType::U8)
        .map_err(|e| e.to_string())
        .and_then(|src| {
            let mut dst = FirImage::new(width, height, PixelType::U8);
            let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FirFilter::Bilinear));
            Resizer::new().resize(&src, &mut dst, &options).map_err(|e| e.to_string())?;
            Ok(dst.into_vec())
        });
    resized.unwrap_or_else(|e| {
        eprintln!("Can't resize image: {}.", e);
        vec![255; (width * height) as usize]
    })
}

/// Grayscale thumbnail of an encoded image, centered and cropped to fill `width`×`height`.
/// On the Kindle this takes ~0.2 s for a 1200 px JPEG, against ~0.4 s for `load_from_memory`
/// followed by `resize_to_fill` and `to_luma8`.
pub fn thumbnail_gray(buf: &[u8], width: u32, height: u32) -> Option<image::GrayImage> {
    let luma = jpeg_luma(buf).or_else(|| decode_limited(buf).ok().map(|img| to_gray(&img)))?;
    use fast_image_resize::{images::Image as FirImage, FilterType as FirFilter, PixelType, ResizeAlg, ResizeOptions, Resizer};
    let (src_width, src_height) = luma.dimensions();
    let src = FirImage::from_vec_u8(src_width, src_height, luma.into_raw(), PixelType::U8).ok()?;
    let mut dst = FirImage::new(width, height, PixelType::U8);
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FirFilter::Bilinear))
                                      .fit_into_destination(Some((0.5, 0.5)));
    Resizer::new().resize(&src, &mut dst, &options).ok()?;
    image::GrayImage::from_raw(width, height, dst.into_vec())
}

// Decodes a JPEG straight to luma: no chroma upsampling nor color conversion (~30 % faster).
fn jpeg_luma(buf: &[u8]) -> Option<image::GrayImage> {
    use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    if !buf.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::Luma)
                                           .set_max_width(MAX_DIMENSION as usize)
                                           .set_max_height(MAX_DIMENSION as usize);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(buf), options);
    let data = decoder.decode().ok()?;
    let (width, height) = decoder.dimensions()?;
    image::GrayImage::from_raw(width as u32, height as u32, data)
}

// Composite over white and convert to the framebuffer's sample format.
fn to_pixmap(rgba: &RgbaImage, samples: usize) -> Pixmap {
    let (width, height) = rgba.dimensions();
    let mut data = Vec::with_capacity(samples * (width * height) as usize);
    for p in rgba.pixels() {
        let [r, g, b, a] = p.0;
        let a = a as u32;
        let blend = |c: u8| ((c as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        let (r, g, b) = (blend(r), blend(g), blend(b));
        if samples >= 3 {
            data.extend_from_slice(&[r, g, b]);
        } else {
            // Rec. 601 luma, in integer arithmetic.
            data.push(((299 * r as u32 + 587 * g as u32 + 114 * b as u32 + 500) / 1000) as u8);
        }
    }
    Pixmap { width, height, samples: if samples >= 3 { 3 } else { 1 }, data }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="16">
        <rect x="0" y="0" width="16" height="16" fill="black"/></svg>"#;

    #[test]
    fn transparent_parts() {
        // The SVG's right half is transparent: drawn over what's there.
        let img = Image::from_memory("icon.svg", SVG).unwrap();
        let (pixmap, alpha) = img.pixmap_alpha(1.0, 1).unwrap();
        let alpha = alpha.unwrap();
        assert_eq!((pixmap.width, pixmap.height, alpha.len()), (32, 16, 32 * 16));
        assert_eq!((alpha[8 * 32 + 4], pixmap.data[8 * 32 + 4]), (255, 0));
        assert_eq!(alpha[8 * 32 + 28], 0);
        // An opaque picture has no opacity to blend with.
        let jpeg = DynamicImage::ImageRgb8(image::RgbImage::new(4, 4));
        assert!(Image::Raster(jpeg).pixmap_alpha(1.0, 1).unwrap().1.is_none());
    }

    #[test]
    fn svg_dims_and_render() {
        let img = Image::from_memory("icon.svg", SVG).unwrap();
        assert_eq!(img.dims(), (32.0, 16.0));
        let pixmap = img.pixmap(2.0, 1).unwrap();
        assert_eq!((pixmap.width, pixmap.height, pixmap.samples), (64, 32, 1));
        assert_eq!(pixmap.data.len(), 64 * 32);
        assert!(pixmap.data[0] < 10);          // Black square on the left.
        assert!(pixmap.data[63] > 245);        // White background on the right.
    }

    #[test]
    fn svg_detected_without_extension() {
        assert!(matches!(Image::from_memory("cover", SVG), Some(Image::Svg(_))));
    }

    #[test]
    fn png_transparency_becomes_white() {
        let mut png = Vec::new();
        let img = RgbaImage::from_pixel(4, 2, image::Rgba([0, 0, 0, 0]));
        DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let img = Image::from_memory("a.png", &png).unwrap();
        assert_eq!(img.dims(), (3.0, 1.5));
        let pixmap = img.pixmap(4.0 / 3.0, 3).unwrap();
        assert_eq!((pixmap.width, pixmap.height, pixmap.samples), (4, 2, 3));
        assert!(pixmap.data.iter().all(|&v| v == 255));
    }

    #[test]
    fn jpeg_decoded_gray() {
        let img = image::RgbImage::from_fn(64, 32, |x, _| if x < 32 { image::Rgb([20, 40, 60]) } else { image::Rgb([240, 230, 220]) });
        let mut jpeg = Vec::new();
        DynamicImage::ImageRgb8(img).write_to(&mut Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
        let gray = Image::gray_from_memory("a.jpg", &jpeg).unwrap();
        assert!(matches!(gray, Image::Raster(DynamicImage::ImageLuma8(_))));
        let color = Image::from_memory("a.jpg", &jpeg).unwrap();
        assert_eq!(gray.dims(), color.dims());
        let (a, b) = (gray.pixmap(0.75, 1).unwrap(), color.pixmap(0.75, 1).unwrap());
        assert_eq!((a.width, a.height), (b.width, b.height));
        assert!(a.data.iter().zip(&b.data).all(|(x, y)| x.abs_diff(*y) <= 3));
    }

    #[test]
    fn oversized_pictures_refused() {
        let wide = image::GrayImage::new(MAX_DIMENSION + 1, 1);
        for format in [image::ImageFormat::Png, image::ImageFormat::Jpeg] {
            let mut buf = Vec::new();
            DynamicImage::ImageLuma8(wide.clone()).write_to(&mut Cursor::new(&mut buf), format).unwrap();
            assert!(Image::from_memory("a", &buf).is_none(), "{:?}", format);
            assert!(Image::gray_from_memory("a", &buf).is_none(), "{:?}", format);
            assert!(thumbnail_gray(&buf, 10, 10).is_none(), "{:?}", format);
        }
        // Within the dimensions, but more memory than allowed once decoded to RGBA.
        let big = image::RgbaImage::new(MAX_DIMENSION, MAX_DIMENSION / 2);
        let mut png = Vec::new();
        DynamicImage::ImageRgba8(big).write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        assert!(Image::from_memory("a.png", &png).is_none());
        // The size alone is still read.
        assert!(Image::dims_from_memory("a.png", &png).is_some());
    }

    #[test]
    fn dims_without_decoding() {
        let mut png = Vec::new();
        DynamicImage::ImageLuma8(image::GrayImage::from_pixel(40, 20, image::Luma([0])))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        assert_eq!(Image::dims_from_memory("a.png", &png), Some((30.0, 15.0)));
        assert_eq!(Image::dims_from_memory("icon.svg", SVG), Some((32.0, 16.0)));
        assert_eq!(Image::dims_from_memory("bad.jpg", b"not an image"), None);
    }

    #[test]
    fn gray_thumbnails_fill_and_crop() {
        // Wide picture: left half black, right half white; the crop keeps the middle.
        let img = image::RgbImage::from_fn(800, 200, |x, _| if x < 400 { image::Rgb([0, 0, 0]) } else { image::Rgb([255, 255, 255]) });
        for format in [image::ImageFormat::Jpeg, image::ImageFormat::Png] {
            let mut buf = Vec::new();
            DynamicImage::ImageRgb8(img.clone()).write_to(&mut Cursor::new(&mut buf), format).unwrap();
            let thumb = thumbnail_gray(&buf, 260, 200).unwrap();
            assert_eq!(thumb.dimensions(), (260, 200));
            assert!(thumb.get_pixel(5, 100).0[0] < 20, "{:?}", format);
            assert!(thumb.get_pixel(254, 100).0[0] > 235, "{:?}", format);
        }
        assert!(thumbnail_gray(b"not an image", 260, 200).is_none());
    }

    #[test]
    fn opaque_gray_fast_path() {
        let img = RgbaImage::from_fn(8, 4, |x, _| if x < 4 { image::Rgba([0, 0, 0, 255]) } else { image::Rgba([255, 255, 255, 255]) });
        let img = Image::Raster(DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(img).to_rgb8()));
        let pixmap = img.pixmap(2.0 / 3.0, 1).unwrap();
        assert_eq!((pixmap.width, pixmap.height, pixmap.samples), (4, 2, 1));
        assert!(pixmap.data[0] < 10);
        assert!(pixmap.data[3] > 245);
    }
}
