//! An RGBA image and a minimal PNG codec for it.
//!
//! The encoder writes 8-bit RGBA, non-interlaced PNGs; the decoder reads
//! what the encoder writes plus every filter type, which covers PNGs saved
//! by other tools in that format. Compression is zlib through
//! `miniz_oxide`, which the workspace already locks.

use std::fmt;
use std::path::Path;

/// Pixels in 8-bit sRGB with straight (not premultiplied) alpha, row by
/// row from the top, and the backing scale they were captured at (device
/// pixels per point).
#[derive(Clone, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    /// `width * height * 4` bytes: R, G, B, A.
    pub pixels: Vec<u8>,
    /// Which capture path produced the pixels (for example
    /// [`super::capture::DRIVER`]), when known. Kept in the PNG as a
    /// `tEXt` chunk, so a baseline records it too; `None` for an image
    /// from elsewhere (or a baseline written before it was recorded).
    pub source: Option<String>,
}

impl fmt::Debug for Image {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Image({}x{} @{}x)", self.width, self.height, self.scale)
    }
}

/// See [`Image::is_blank`].
const BLANK_SHARE: f64 = 0.995;

impl Image {
    /// A `width` × `height` image filled with `rgba`.
    pub fn filled(width: u32, height: u32, rgba: [u8; 4]) -> Self {
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            pixels.extend_from_slice(&rgba);
        }
        Image {
            width,
            height,
            scale: 1.0,
            pixels,
            source: None,
        }
    }

    /// The share of pixels (0..=1) that are exactly the image's most
    /// common colour.
    pub fn dominant_share(&self) -> f64 {
        let mut counts: std::collections::HashMap<[u8; 4], usize> =
            std::collections::HashMap::new();
        let pixels = self.pixels.as_chunks::<4>().0;
        for px in pixels {
            *counts.entry(*px).or_default() += 1;
        }
        let top = counts.values().copied().max().unwrap_or(0);
        if pixels.is_empty() {
            1.0
        } else {
            top as f64 / pixels.len() as f64
        }
    }

    /// Whether the image is (nearly) one colour: at least
    /// `BLANK_SHARE` (99.5%) of its pixels identical. A window capture never is
    /// (text, controls and borders cover more than that), so a blank one
    /// means nothing was drawn (a glass backdrop with no content, a
    /// window captured before it painted).
    pub fn is_blank(&self) -> bool {
        self.dominant_share() >= BLANK_SHARE
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [
            self.pixels[i],
            self.pixels[i + 1],
            self.pixels[i + 2],
            self.pixels[i + 3],
        ]
    }

    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        let i = ((y * self.width + x) * 4) as usize;
        self.pixels[i..i + 4].copy_from_slice(&rgba);
    }

    /// Composite the image over an opaque `background` (straight alpha),
    /// leaving every pixel opaque: what the window looks like where its
    /// views leave the backdrop showing.
    pub fn flatten_over(&mut self, background: [u8; 3]) {
        for px in self.pixels.as_chunks_mut::<4>().0 {
            let a = px[3] as u32;
            for c in 0..3 {
                px[c] = ((px[c] as u32 * a + background[c] as u32 * (255 - a) + 127) / 255) as u8;
            }
            px[3] = 255;
        }
    }

    /// Draw `top` over this image with its top-left corner at pixel
    /// (`x`, `y`), alpha-blended; what falls outside is clipped.
    pub fn draw_over(&mut self, top: &Image, x: i64, y: i64) {
        for ty in 0..top.height {
            let dy = y + i64::from(ty);
            if dy < 0 || dy >= i64::from(self.height) {
                continue;
            }
            for tx in 0..top.width {
                let dx = x + i64::from(tx);
                if dx < 0 || dx >= i64::from(self.width) {
                    continue;
                }
                let [r, g, b, a] = top.pixel(tx, ty);
                let under = self.pixel(dx as u32, dy as u32);
                let blend = |t: u8, u: u8| {
                    ((u32::from(t) * u32::from(a) + u32::from(u) * (255 - u32::from(a)) + 127)
                        / 255) as u8
                };
                let alpha = (u32::from(a) + u32::from(under[3]) * (255 - u32::from(a)) / 255) as u8;
                self.set_pixel(
                    dx as u32,
                    dy as u32,
                    [
                        blend(r, under[0]),
                        blend(g, under[1]),
                        blend(b, under[2]),
                        alpha,
                    ],
                );
            }
        }
    }

    /// The `w`×`h` pixels from (`x`, `y`), clamped to the image.
    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Image {
        let (w, h) = (
            w.min(self.width.saturating_sub(x)),
            h.min(self.height.saturating_sub(y)),
        );
        let mut part = Image::filled(w, h, [0; 4]);
        part.scale = self.scale;
        for row in 0..h {
            for column in 0..w {
                part.set_pixel(column, row, self.pixel(x + column, y + row));
            }
        }
        part
    }

    /// Fill a rectangle of device pixels (clamped to the image).
    pub fn fill_rect(&mut self, x: u32, y: u32, w: u32, h: u32, rgba: [u8; 4]) {
        for yy in y..(y + h).min(self.height) {
            for xx in x..(x + w).min(self.width) {
                self.set_pixel(xx, yy, rgba);
            }
        }
    }

    /// Encode as PNG. The scale is stored in a `pHYs` chunk as pixels per
    /// metre at 72 points per inch, so the decoder restores it.
    pub fn to_png(&self) -> Vec<u8> {
        let mut raw = Vec::with_capacity(((self.width * 4 + 1) * self.height) as usize);
        let stride = (self.width * 4) as usize;
        for row in self.pixels.chunks(stride.max(1)) {
            raw.push(0); // filter: none
            raw.extend_from_slice(row);
        }
        let mut out = Vec::new();
        out.extend_from_slice(&SIGNATURE);
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&self.width.to_be_bytes());
        ihdr.extend_from_slice(&self.height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit, RGBA, deflate, adaptive, no interlace
        chunk(&mut out, b"IHDR", &ihdr);
        let ppm = (self.scale * POINTS_PER_METRE).round() as u32;
        let mut phys = Vec::with_capacity(9);
        phys.extend_from_slice(&ppm.to_be_bytes());
        phys.extend_from_slice(&ppm.to_be_bytes());
        phys.push(1); // metres
        chunk(&mut out, b"pHYs", &phys);
        if let Some(source) = &self.source {
            let mut text = SOURCE_KEYWORD.to_vec();
            text.push(0);
            text.extend(
                source
                    .chars()
                    .map(|c| if c.is_ascii() { c as u8 } else { b'?' }),
            );
            chunk(&mut out, b"tEXt", &text);
        }
        chunk(
            &mut out,
            b"IDAT",
            &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6),
        );
        chunk(&mut out, b"IEND", &[]);
        out
    }

    /// Decode an 8-bit RGBA or RGB, non-interlaced PNG.
    pub fn from_png(bytes: &[u8]) -> Result<Image, String> {
        if bytes.len() < 8 || bytes[..8] != SIGNATURE {
            return Err("not a PNG".into());
        }
        let mut pos = 8;
        let (mut width, mut height, mut channels) = (0u32, 0u32, 0usize);
        let mut scale = 1.0f32;
        let mut source = None;
        let mut idat = Vec::new();
        while pos + 8 <= bytes.len() {
            let len = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
            let kind = &bytes[pos + 4..pos + 8];
            let data = bytes
                .get(pos + 8..pos + 8 + len)
                .ok_or("truncated PNG chunk")?;
            match kind {
                b"IHDR" => {
                    width = u32::from_be_bytes(data[0..4].try_into().unwrap());
                    height = u32::from_be_bytes(data[4..8].try_into().unwrap());
                    let (depth, color, interlace) = (data[8], data[9], data[12]);
                    channels = match (depth, color) {
                        (8, 6) => 4,
                        (8, 2) => 3,
                        _ => return Err(format!("unsupported PNG: depth {depth}, colour {color}")),
                    };
                    if interlace != 0 {
                        return Err("interlaced PNGs are not supported".into());
                    }
                }
                b"pHYs" if data.len() >= 9 && data[8] == 1 => {
                    let ppm = u32::from_be_bytes(data[0..4].try_into().unwrap());
                    scale = ((ppm as f32 / POINTS_PER_METRE) * 4.0).round() / 4.0;
                    if scale <= 0.0 {
                        scale = 1.0;
                    }
                }
                b"tEXt"
                    if data.starts_with(SOURCE_KEYWORD)
                        && data.get(SOURCE_KEYWORD.len()) == Some(&0) =>
                {
                    let text = &data[SOURCE_KEYWORD.len() + 1..];
                    source = Some(text.iter().map(|&b| b as char).collect());
                }
                b"IDAT" => idat.extend_from_slice(data),
                b"IEND" => break,
                _ => {}
            }
            pos += 12 + len;
        }
        if channels == 0 {
            return Err("PNG without IHDR".into());
        }
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&idat)
            .map_err(|e| format!("bad PNG data: {e:?}"))?;
        let stride = width as usize * channels;
        if raw.len() < (stride + 1) * height as usize {
            return Err("PNG data too short".into());
        }
        let mut rows = vec![0u8; stride * height as usize];
        for y in 0..height as usize {
            let filter = raw[y * (stride + 1)];
            let line = &raw[y * (stride + 1) + 1..(y + 1) * (stride + 1)];
            for x in 0..stride {
                let a = if x >= channels {
                    rows[y * stride + x - channels]
                } else {
                    0
                };
                let b = if y > 0 { rows[(y - 1) * stride + x] } else { 0 };
                let c = if x >= channels && y > 0 {
                    rows[(y - 1) * stride + x - channels]
                } else {
                    0
                };
                let predicted = match filter {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                    4 => paeth(a, b, c),
                    f => return Err(format!("bad PNG filter {f}")),
                };
                rows[y * stride + x] = line[x].wrapping_add(predicted);
            }
        }
        let pixels = if channels == 4 {
            rows
        } else {
            rows.chunks(3)
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect()
        };
        Ok(Image {
            width,
            height,
            scale,
            pixels,
            source,
        })
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(path, self.to_png()).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn load(path: &Path) -> Result<Image, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Image::from_png(&bytes).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// 72 points per inch, in points per metre.
const POINTS_PER_METRE: f32 = 72.0 / 0.0254;

/// The `tEXt` keyword [`Image::source`] is stored under.
const SOURCE_KEYWORD: &[u8] = b"aluminium-capture-source";

const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc = Crc::new();
    crc.update(kind);
    crc.update(data);
    out.extend_from_slice(&crc.finish().to_be_bytes());
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = (
        (p - i16::from(a)).abs(),
        (p - i16::from(b)).abs(),
        (p - i16::from(c)).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// CRC-32 (ISO 3309), as PNG chunks use.
struct Crc(u32);

impl Crc {
    fn new() -> Self {
        Crc(0xffff_ffff)
    }
    fn update(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            let mut c = (self.0 ^ u32::from(byte)) & 0xff;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            self.0 = c ^ (self.0 >> 8);
        }
    }
    fn finish(&self) -> u32 {
        self.0 ^ 0xffff_ffff
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An opaque top replaces what it covers; a clear one leaves it; what
    /// falls outside is clipped.
    #[test]
    fn draw_over_blends_and_clips() {
        let mut base = Image::filled(4, 4, [255, 255, 255, 255]);
        let mut top = Image::filled(2, 2, [0, 0, 0, 255]);
        top.set_pixel(1, 1, [0, 0, 0, 0]);
        base.draw_over(&top, 3, -1);
        assert_eq!(base.pixel(3, 0), [0, 0, 0, 255]);
        assert_eq!(base.pixel(2, 0), [255, 255, 255, 255]);
        base.draw_over(&top, 0, 2);
        assert_eq!(base.pixel(0, 2), [0, 0, 0, 255]);
        assert_eq!(base.pixel(1, 3), [255, 255, 255, 255]);
    }

    #[test]
    fn flattening_composites_over_the_background() {
        let mut image = Image::filled(3, 1, [0, 0, 0, 0]);
        image.set_pixel(1, 0, [255, 255, 255, 255]);
        image.set_pixel(2, 0, [255, 0, 0, 128]);
        image.flatten_over([30, 30, 30]);
        assert_eq!(image.pixel(0, 0), [30, 30, 30, 255]);
        assert_eq!(image.pixel(1, 0), [255, 255, 255, 255]);
        assert_eq!(image.pixel(2, 0), [143, 15, 15, 255]);
    }

    #[test]
    fn png_round_trips_pixels_and_scale() {
        let mut image = Image::filled(7, 5, [10, 20, 30, 255]);
        image.set_pixel(3, 2, [255, 0, 0, 128]);
        image.scale = 2.0;
        let decoded = Image::from_png(&image.to_png()).unwrap();
        assert_eq!(decoded, image);
        assert_eq!(decoded.source, None);
    }

    #[test]
    fn png_round_trips_the_capture_source() {
        let mut image = Image::filled(3, 2, [1, 2, 3, 255]);
        image.source = Some("test kit: PrintWindow".into());
        let decoded = Image::from_png(&image.to_png()).unwrap();
        assert_eq!(decoded.source.as_deref(), Some("test kit: PrintWindow"));
        assert_eq!(decoded, image);
    }

    #[test]
    fn the_crc_matches_the_png_reference() {
        // The IEND chunk's CRC is fixed: AE 42 60 82.
        let mut crc = Crc::new();
        crc.update(b"IEND");
        assert_eq!(crc.finish(), 0xae42_6082);
    }

    #[test]
    fn every_filter_type_decodes() {
        // Re-encode a gradient by hand with each filter and decode it.
        let (w, h) = (4u32, 3u32);
        let source = Image {
            width: w,
            height: h,
            scale: 1.0,
            pixels: (0..w * h * 4).map(|i| (i * 7 % 251) as u8).collect(),
            source: None,
        };
        for filter in 0u8..=4 {
            let stride = (w * 4) as usize;
            let px = &source.pixels;
            let mut raw = Vec::new();
            for y in 0..h as usize {
                raw.push(filter);
                for x in 0..stride {
                    let a = if x >= 4 { px[y * stride + x - 4] } else { 0 };
                    let b = if y > 0 { px[(y - 1) * stride + x] } else { 0 };
                    let c = if x >= 4 && y > 0 {
                        px[(y - 1) * stride + x - 4]
                    } else {
                        0
                    };
                    let pred = match filter {
                        0 => 0,
                        1 => a,
                        2 => b,
                        3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                        _ => paeth(a, b, c),
                    };
                    raw.push(px[y * stride + x].wrapping_sub(pred));
                }
            }
            let mut png = Vec::from(SIGNATURE);
            let mut ihdr = Vec::new();
            ihdr.extend_from_slice(&w.to_be_bytes());
            ihdr.extend_from_slice(&h.to_be_bytes());
            ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
            chunk(&mut png, b"IHDR", &ihdr);
            chunk(
                &mut png,
                b"IDAT",
                &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6),
            );
            chunk(&mut png, b"IEND", &[]);
            assert_eq!(
                Image::from_png(&png).unwrap().pixels,
                source.pixels,
                "filter {filter}"
            );
        }
    }
}
