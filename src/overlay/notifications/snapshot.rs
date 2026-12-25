#[path = "marker.rs"]
mod marker;
fn font_read(img: &RgbImage, x: u32, y: u32) -> Option<String> {
    let cols: [[u8; 6]; 42] = std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let [r, g, b] = img.get_pixel(x + i as u32, y + j as u32).0.map(i32::from);
            if r >= 45 && (5 * g - 4 * r).abs() < 55 && (25 * b - 18 * r).abs() < 280 {
                r as u8
            } else {
                0
            }
        })
    });
    marker::read(&cols)
}
use crate::eat::vision::Frame;
use image::{
    ImageFormat, RgbImage,
    imageops::{self, FilterType},
};
use std::io::Cursor;
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Security::Cryptography::CryptographicBuffer,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

pub struct Snapshot {
    pub game: Vec<u8>,
    pub crop: Vec<u8>,
    pub reading: Option<String>,
}
fn png(image: &RgbImage) -> Result<Vec<u8>, &'static str> {
    let mut out = Cursor::new(Vec::new());
    image
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|_| "PNG encoding failed")?;
    Ok(out.into_inner())
}
// The peach lettering has a nearly constant color ratio, even on dark backdrops.
fn ink(pixel: &image::Rgb<u8>) -> bool {
    let [r, g, b] = pixel.0.map(i32::from);
    r >= 130 && (g * 5 - r * 4).abs() < 28 && (25 * b - 18 * r).abs() < 145
}
fn mask(img: &RgbImage, x: u32, y: u32, width: u32) -> u64 {
    (0..width).fold(0, |bits, k| {
        bits | (u64::from(ink(img.get_pixel(x + k, y))) << k)
    })
}
fn anchor(img: &RgbImage) -> Option<(u32, u32, u32)> {
    // Six rows of "Body Fatigue:" from the supplied HUD sample.
    let label = [
        0x1e000078,
        0x19023f430a2c6c,
        0x272326610eae38,
        0xfa5a677872148,
        0x2fca2f184e968,
        0x3e67a200826738,
    ];
    let compact = [
        0x180001c,
        0xc823e0628336,
        0x139324c23bb9c,
        0x1794a4af18084,
        0x17c80e21bef4,
        0x733808009b8c,
    ];
    for y in 103..=111 {
        for x in 244..=278 {
            for (pattern, width, offset) in [(&label, 54, 58), (&compact, 51, 53)] {
                let diff: u32 = (0..6)
                    .map(|j| (mask(img, x, y + j, width) ^ pattern[j as usize]).count_ones())
                    .sum();
                if diff <= 35 {
                    return Some((x, y, offset));
                }
            }
        }
    }
    None
}
fn parse_reading(raw: &str) -> Option<String> {
    let compact = raw.replace(' ', "");
    let number = compact.strip_suffix('%')?;
    if !number.chars().all(|c| c.is_ascii_digit() || c == '.')
        || number.ends_with('.')
        || number.starts_with('.')
        || number.len() > 6
    {
        return None;
    }
    crate::strike::percent(number)?;
    Some(compact)
}
// Six-bit column masks measured from the user's HUD. The same glyph
// can have different antialiasing depending on the subpixel position.

fn builtin(glyph: &[u8]) -> Option<char> {
    Some(match glyph {
        [48, 44, 38, 39, 60] | [56, 36, 38, 62, 24] => '0',
        [48, 30] | [48, 14] | [63] => '1',
        [16, 59, 63, 55, 18]
        | [48, 59, 63, 54, 16]
        | [49, 59, 63, 54, 48]
        | [59, 61, 55, 18 | 50, 48] => '2',
        [35, 47, 63, 27] | [39, 47, 31] | [39, 47, 63] => '3',
        [60, 27, 25] => '6',
        [30 | 63, 61, 22, 3] => '8',
        [9, 57, 15, 12] => '7',
        [4, 60, 6, 4] | [6, 28, 14, 4] | [6, 4, 60, 7] => '4',
        [32] => '.',
        [32, 19, 44, 50, 3]
        | [50, 11, 52, 50]
        | [50, 11, 52, 58, 1]
        | [34, 27, 44, 54]
        | [19, 11, 52, 18]
        | [34, 27, 44, 54, 3]
        | [32, 19, 10, 52, 18] => '%',
        _ => return None,
    })
}
// The game can draw adjacent digits, the decimal point and the percent
// sign without a blank column. Try complete glyphs at every boundary and
// only accept a single valid interpretation of the entire reading.
fn read_columns(cols: &[u8]) -> Option<String> {
    fn decode(mut cols: &[u8], text: &mut String, result: &mut Option<String>) -> Option<()> {
        while let [0, rest @ ..] = cols {
            cols = rest;
        }
        if cols.is_empty() {
            if let Some(value) = parse_reading(text) {
                if result.as_ref().is_some_and(|old| old != &value) {
                    return None;
                }
                *result = Some(value);
            }
            return Some(());
        }
        if text.len() >= 7 || text.ends_with('%') {
            return Some(());
        }
        for n in 1..=cols.len().min(5) {
            if let Some(ch) = builtin(&cols[..n]) {
                text.push(ch);
                decode(&cols[n..], text, result)?;
                text.pop();
            }
        }
        Some(())
    }
    let mut result = None;
    decode(cols, &mut String::with_capacity(7), &mut result)?;
    result
}
fn columns(img: &RgbImage, x: u32, y: u32) -> [u8; 42] {
    std::array::from_fn(|i| {
        (0..6).fold(0, |col, j| {
            col | (u8::from(ink(img.get_pixel(x + i as u32, y + j))) << j)
        })
    })
}
fn recognize(img: &RgbImage, x: u32, y: u32) -> Option<String> {
    let mut cols = columns(img, x, y);
    // A single antialiased decimal pixel can fall just outside the ink mask.
    for i in 1..cols.len() - 1 {
        if cols[i] == 0 && cols[i - 1] != 0 && cols[i + 1] == 0 {
            let [r, g, b] = img.get_pixel(x + i as u32, y + 5).0.map(i32::from);
            if r >= 150 && (5 * g - 4 * r).abs() < 60 && (25 * b - 18 * r).abs() < 300 {
                cols[i] = 32;
            }
        }
    }
    if let Some(value) = read_columns(&cols) {
        return Some(value);
    }
    if let Some(value) = font_read(img, x, y) {
        return Some(value);
    }
    // Recover a single antialiasing pixel only if all matches agree.
    let mut candidate = None;
    for i in 0..cols.len() {
        if cols[i] == 0 {
            continue;
        }
        for bit in 0..6 {
            let mut variant = cols;
            variant[i] ^= 1 << bit;
            if variant[i] == 0 {
                continue;
            }
            if let Some(value) = read_columns(&variant) {
                if candidate.as_ref().is_some_and(|v| v != &value) {
                    return None;
                }
                candidate = Some(value);
            }
        }
    }
    if candidate.is_some() {
        return candidate;
    }
    let glyphs = image::GrayImage::from_fn(58, 16, |i, j| {
        let p = img.get_pixel(x - 4 + i, y - 5 + j);
        image::Luma([if i >= 3 && (4..12).contains(&j) && ink(p) {
            0u8
        } else {
            255
        }])
    });
    ocr_pair(&glyphs, [6, 9], parse_reading)
}
pub(crate) fn ocr_pair<T: PartialEq>(
    glyphs: &image::GrayImage,
    scales: [u32; 2],
    parse: impl Fn(&str) -> Option<T>,
) -> Option<T> {
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED).ok()?;
    }
    let result = (|| {
        let engine = OcrEngine::TryCreateFromUserProfileLanguages().ok()?;
        let read = |scale: u32| {
            let up = imageops::resize(
                glyphs,
                glyphs.width() * scale,
                glyphs.height() * scale,
                FilterType::Triangle,
            );
            let buffer = CryptographicBuffer::CreateFromByteArray(up.as_raw()).ok()?;
            let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
                &buffer,
                BitmapPixelFormat::Gray8,
                up.width() as i32,
                up.height() as i32,
            )
            .ok()?;
            let text = engine
                .RecognizeAsync(&bitmap)
                .ok()?
                .join()
                .ok()?
                .Text()
                .ok()?
                .to_string();
            parse(&text)
        };
        let first = read(scales[0])?;
        (first == read(scales[1])?).then_some(first)
    })();
    unsafe {
        RoUninitialize();
    }
    result
}
pub(crate) fn signature(frame: &Frame) -> Option<[u8; 42]> {
    let img = hud(frame);
    let (x, y, d) = anchor(&img)?;
    let cols = columns(&img, x + d, y);
    (cols.iter().filter(|&&c| c != 0).count() >= 6).then_some(cols)
}
fn hud(frame: &Frame) -> RgbImage {
    RgbImage::from_fn(384, 130, |x, y| {
        let [_, r, g, b] = frame.0[(800 * y + x) as usize].to_be_bytes();
        image::Rgb([r, g, b])
    })
}
pub(crate) fn read_frame(frame: Frame) -> Option<u32> {
    let img = hud(&frame);
    let (x, y, d) = anchor(&img)?;
    let text = recognize(&img, x + d, y)?;
    crate::strike::percent(text.strip_suffix('%')?)
}
pub fn make(frame: Frame) -> Result<Snapshot, &'static str> {
    let img = RgbImage::from_fn(800, 599, |x, y| {
        let [_, r, g, b] = frame.0[(800 * y + x) as usize].to_be_bytes();
        image::Rgb([r, g, b])
    });
    let pos = anchor(&img);
    let reading = pos.and_then(|(x, y, offset)| recognize(&img, x + offset, y));
    let (x, y, _) = pos.unwrap_or((269, 107, 58));
    let mut small = imageops::crop_imm(&img, x - 8, y - 7, 118, 21).to_image();
    if pos.is_some() {
        // Keep the antialiased strokes, suppress scenery and bright clothing.
        for (_, row, p) in small.enumerate_pixels_mut() {
            let [r, g, b] = p.0.map(i32::from);
            if (6..=13).contains(&row)
                && (g * 5 - r * 4).abs() <= 50
                && (25 * b - 18 * r).abs() <= 260
            {
                p.0 = [r, g, b].map(|v| ((v - 30) * 14 / 10).clamp(14, 255) as u8);
            } else {
                p.0 = [14, 14, 16];
            }
        }
    }
    let large = imageops::resize(&small, 944, 168, FilterType::CatmullRom);
    let sharp = imageops::unsharpen(&large, 2.4, 3);
    Ok(Snapshot {
        game: png(&img)?,
        crop: png(&sharp)?,
        reading,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Local Roblox decimal screenshot"]
    fn decimal_sample() {
        for (name, expected) in [
            ("fatlive", "0.01%"),
            ("fat434", "4.34%"),
            ("fat1237", "12.37%"),
        ] {
            let img = image::open(format!("target/{name}.png"))
                .unwrap()
                .into_rgb8();
            let shot = make(Frame(
                img.pixels()
                    .map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]]))
                    .collect(),
            ))
            .unwrap();
            std::fs::write(format!("target/{name}-sharp.png"), shot.crop).unwrap();
            assert_eq!(shot.reading.as_deref(), Some(expected));
        }
    }
    #[test]
    fn touching_digits_and_decimal_point() {
        for edge in [18, 50] {
            let cols = [
                0, 59, 61, 55, edge, 48, 32, 0, 63, 61, 22, 3, 6, 4, 60, 7, 0, 50, 11, 52, 58, 1,
            ];
            assert_eq!(read_columns(&cols).as_deref(), Some("2.84%"));
            assert_eq!(read_columns(&cols[..16]), None);
        }
        // A small dot between a pair of digits must not disappear.
        assert_eq!(
            read_columns(&[63, 32, 63, 63, 50, 11, 52, 50]).as_deref(),
            Some("1.11%")
        );
    }

    #[test]
    #[ignore = "Local client screenshot and HUD crop"]
    fn startup_samples() {
        for (name, left, top, x, y) in [("client", 1, 31, 0, 0), ("hud", 0, 0, 232, 77)] {
            let img = image::open(format!("target/fatigue-{name}.png"))
                .unwrap()
                .into_rgb8();
            let mut frame = Frame(vec![0; 800 * 599]);
            for (i, j, p) in img.enumerate_pixels() {
                if i >= left && j >= top && i - left + x < 800 && j - top + y < 599 {
                    frame.0[((j - top + y) * 800 + i - left + x) as usize] =
                        u32::from_be_bytes([0, p[0], p[1], p[2]]);
                }
            }
            assert_eq!(read_frame(frame), Some(284), "{name}");
        }
    }

    #[test]
    fn rejects_uncertain_text() {
        assert_eq!(
            read_columns(&[63, 0, 32, 0, 48, 44, 38, 39, 60, 0, 34, 27, 44, 54, 3],).as_deref(),
            Some("1.0%")
        );
        assert!(read_columns(&[63, 0, 27, 0, 34, 27, 44, 54, 3]).is_none());
        assert_eq!(parse_reading("12.34 %").as_deref(), Some("12.34%"));
        for bad in ["O%", "101%", "0.001%", "34", "1..3%", ""] {
            assert!(parse_reading(bad).is_none());
        }
    }
    #[test]
    #[ignore = "Local HUD screenshots"]
    fn sample() {
        for (name, w, x, y) in [
            ("fatigue", 99, 255, 89),
            ("ea5be", 800, 0, 0),
            ("eleven", 140, 237, 89),
            ("twelve", 132, 237, 79),
        ] {
            let bytes = std::fs::read(format!("target/{name}.rgb")).unwrap();
            let mut f = Frame(vec![0; 800 * 599]);
            for (i, p) in bytes.as_chunks::<3>().0.iter().enumerate() {
                f.0[(y + i / w) * 800 + x + i % w] = u32::from_be_bytes([0, p[0], p[1], p[2]]);
            }
            assert_eq!(
                read_frame(Frame(f.0.clone())),
                Some(match name {
                    "eleven" => 1182,
                    "twelve" => 1236,
                    _ => 0,
                })
            );
            let shot = make(f).unwrap();
            std::fs::write(format!("target/{name}-sharp.png"), &shot.crop).unwrap();
            assert_eq!(
                shot.reading.as_deref(),
                Some(if name == "eleven" {
                    "11.82%"
                } else if name == "twelve" {
                    "12.36%"
                } else {
                    "0%"
                }),
                "{name}"
            );
        }
    }
}
