//! Photos of a chat, decoded in memory so they are shown without leaving encrypted storage.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, RgbaImage};

/// Pixels ready to draw: opaque RGBA, turned the way the camera was held.
pub struct Photo {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// A picture from a peer may not claim more than this on either side, nor use more memory.
const MAX_SIDE: u32 = 16_384;
const MAX_DECODE_BYTES: u64 = 512 * 1024 * 1024;
/// A larger file is only shown as a file.
const MAX_PHOTO_FILE_BYTES: u64 = 100 * 1024 * 1024;

/// The small copy that arrives before a large photo: no side longer than this, and small enough to
/// go through the mailbox at once.
const SMALL_SIDES: [u32; 3] = [1280, 960, 640];
pub(crate) const SMALL_MAX_BYTES: usize = 400 * 1024;

/// Whether the app can show a file of this name itself.
pub fn is_photo_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        ["jpg", "jpeg", "png", "webp", "gif"].iter().any(|e| ext.eq_ignore_ascii_case(e))
    })
}

/// Decode the photo a transcript row points to, no side longer than `max_side`.
/// Slow for a large photo: call it off the UI thread.
pub fn load(local_path: &str, max_side: u32) -> Result<Photo, String> {
    decode(&photo_bytes(local_path)?, max_side)
}

fn photo_bytes(local_path: &str) -> Result<Vec<u8>, String> {
    let cfg = crate::local_media::active_config();
    if crate::local_media::len(&cfg, local_path).is_some_and(|n| n > MAX_PHOTO_FILE_BYTES) {
        return Err("photo file is too large to show".into());
    }
    crate::local_media::read(&cfg, local_path)
}

/// A small JPEG of a photo. It has none of what a camera adds, such as the place.
pub(crate) fn small_copy(local_path: &str) -> Result<Vec<u8>, String> {
    small_copy_of(&photo_bytes(local_path)?)
}

fn small_copy_of(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let photo = decode(bytes, SMALL_SIDES[0])?;
    let (width, height) = (photo.width, photo.height);
    let photo = RgbaImage::from_raw(width, height, photo.rgba).ok_or("photo has the wrong size")?;
    let photo = DynamicImage::from(DynamicImage::from(photo).into_rgb8());
    for side in SMALL_SIDES {
        let mut out = Vec::new();
        let smaller = if width.max(height) > side { photo.thumbnail(side, side) } else { photo.clone() };
        JpegEncoder::new_with_quality(&mut out, 80).encode_image(&smaller).map_err(|e| e.to_string())?;
        if out.len() <= SMALL_MAX_BYTES {
            return Ok(out);
        }
    }
    Err("photo has no small copy".into())
}

fn decode(bytes: &[u8], max_side: u32) -> Result<Photo, String> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let orientation = decoder.orientation().map_err(|e| e.to_string())?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    if picture.width().max(picture.height()) > max_side {
        picture = picture.thumbnail(max_side, max_side);
    }
    picture.apply_orientation(orientation);
    let see_through = picture.color().has_alpha();
    let mut rgba = picture.into_rgba8();
    if see_through {
        for px in rgba.pixels_mut() {
            let [r, g, b, a] = px.0.map(u32::from);
            // On white, as other viewers show it.
            let on_white = |c: u32| ((c * a + 255 * (255 - a)) / 255) as u8;
            px.0 = [on_white(r), on_white(g), on_white(b), 255];
        }
    }
    Ok(Photo {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba};

    fn encoded(picture: DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        picture.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn names_of_photos() {
        assert!(is_photo_name("IMG_1.JPG") && is_photo_name("a.b.webp"));
        assert!(!is_photo_name("report.pdf") && !is_photo_name("png") && !is_photo_name("a.svg"));
    }

    #[test]
    fn large_photo_is_reduced_in_its_own_shape() {
        let bytes = encoded(DynamicImage::new_rgb8(800, 400), ImageFormat::Jpeg);
        let photo = decode(&bytes, 200).unwrap();
        assert_eq!((photo.width, photo.height), (200, 100));
        assert_eq!(photo.rgba.len(), 200 * 100 * 4);
        let small = decode(&encoded(DynamicImage::new_rgb8(8, 4), ImageFormat::Png), 200).unwrap();
        assert_eq!((small.width, small.height), (8, 4));
    }

    #[test]
    fn see_through_parts_are_white() {
        let clear = RgbaImage::from_pixel(2, 2, Rgba([0, 0, 0, 0]));
        let photo = decode(&encoded(clear.into(), ImageFormat::Png), 200).unwrap();
        assert!(photo.rgba.iter().all(|b| *b == 255));
    }

    #[test]
    fn sideways_camera_photo_is_turned() {
        let jpeg = encoded(DynamicImage::new_rgb8(40, 20), ImageFormat::Jpeg);
        // EXIF block with one entry: orientation 6, a quarter turn.
        let exif = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let mut turned = jpeg[..2].to_vec();
        turned.extend([0xff, 0xe1]);
        turned.extend((exif.len() as u16 + 2).to_be_bytes());
        turned.extend(exif);
        turned.extend(&jpeg[2..]);
        let photo = decode(&turned, 200).unwrap();
        assert_eq!((photo.width, photo.height), (20, 40));
    }

    #[test]
    fn small_copy_keeps_the_shape_and_always_fits() {
        // Noise is the worst case for JPEG.
        let mut seed = 1u32;
        let noise = RgbaImage::from_fn(3000, 1500, |_, _| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let [a, b, c, _] = seed.to_be_bytes();
            Rgba([a, b, c, 255])
        });
        for picture in [noise.into(), DynamicImage::new_rgb8(3000, 1500)] {
            let small = small_copy_of(&encoded(picture, ImageFormat::Png)).unwrap();
            assert!(small.len() <= SMALL_MAX_BYTES);
            let photo = decode(&small, 4000).unwrap();
            assert_eq!(photo.width, photo.height * 2);
        }
    }

    #[test]
    fn damaged_or_huge_pictures_are_refused() {
        assert!(decode(b"not a picture", 200).is_err());
        let mut png = encoded(DynamicImage::new_rgb8(4, 4), ImageFormat::Png);
        png[16..20].copy_from_slice(&60_000u32.to_be_bytes());
        assert!(decode(&png, 200).is_err());
    }
}
