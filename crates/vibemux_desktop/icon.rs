//! The window icon.
//!
//! Renders the unified VibeMux mark: a warm terracotta gradient rounded
//! squircle with a subtle bevel rim and dual converging multiplexer lanes
//! forming a crisp "V", matching `crates/vibemux_web/web/public/vibemux_icon.svg`.
//! Produces a 256x256 PNG and a multi-resolution ICO (16, 32, 48, 64, 256)
//! deterministically with zero external image library dependencies.

use std::fs;
use std::io;
use std::path::Path;

const PNG_SIZE: usize = 256;
const ICO_SIZES: [usize; 5] = [16, 32, 48, 64, 256];
const SUPERSAMPLE: usize = 4;

const BG_TOP: [f64; 3] = [223.0, 123.0, 87.0]; // #DF7B57
const BG_MID: [f64; 3] = [201.0, 100.0, 66.0]; // #C96442
const BG_BOT: [f64; 3] = [168.0, 76.0, 46.0]; // #A84C2E
const INK: [f64; 3] = [24.0, 23.0, 21.0]; // #181715
const IVORY: [f64; 3] = [250.0, 249.0, 245.0]; // #FAF9F5

/// Outer V polygon in the SVG's 64x64 coordinate system.
const OUTER_V: [(f64, f64); 7] = [
    (11.5, 16.0),
    (20.5, 16.0),
    (32.0, 39.5),
    (43.5, 16.0),
    (52.5, 16.0),
    (35.4, 50.0),
    (28.6, 50.0),
];

/// Inner multiplexed harmonic chevron in the SVG's 64x64 coordinate system.
const INNER_V: [(f64, f64); 7] = [
    (23.5, 16.0),
    (29.4, 16.0),
    (32.0, 21.8),
    (34.6, 16.0),
    (40.5, 16.0),
    (34.2, 29.2),
    (29.8, 29.2),
];

/// Writes `icon.png` (256x256) and `icon.ico` (16/32/48/64/256) into `directory`.
pub fn write_icons(directory: &Path) -> io::Result<()> {
    fs::create_dir_all(directory)?;
    let large = render(PNG_SIZE);
    fs::write(directory.join("icon.png"), png_bytes(&large, PNG_SIZE))?;
    fs::write(directory.join("icon.ico"), multi_ico_bytes(&large))?;
    Ok(())
}

fn render(size: usize) -> Vec<[u8; 4]> {
    let scale = size as f64 / 64.0;
    let samples = (SUPERSAMPLE * SUPERSAMPLE) as f64;
    let mut pixels = Vec::with_capacity(size * size);
    for py in 0..size {
        for px in 0..size {
            let mut r_sum = 0.0;
            let mut g_sum = 0.0;
            let mut b_sum = 0.0;
            let mut hits = 0usize;
            for sy in 0..SUPERSAMPLE {
                for sx in 0..SUPERSAMPLE {
                    let x = (px as f64 + (sx as f64 + 0.5) / SUPERSAMPLE as f64) / scale;
                    let y = (py as f64 + (sy as f64 + 0.5) / SUPERSAMPLE as f64) / scale;
                    if !inside_rounded_square(x, y, 64.0, 16.0) {
                        continue;
                    }
                    hits += 1;
                    let color = sample_color(x, y);
                    r_sum += color[0];
                    g_sum += color[1];
                    b_sum += color[2];
                }
            }
            if hits == 0 {
                pixels.push([0, 0, 0, 0]);
                continue;
            }
            let denom = hits as f64;
            pixels.push([
                round(r_sum / denom),
                round(g_sum / denom),
                round(b_sum / denom),
                round(denom / samples * 255.0),
            ]);
        }
    }
    pixels
}

fn sample_color(x: f64, y: f64) -> [f64; 3] {
    if inside_polygon(x, y, &OUTER_V) {
        return INK;
    }
    if inside_polygon(x, y, &INNER_V) {
        return IVORY;
    }
    // Directional terracotta gradient from (8, 4) to (56, 60).
    let t = (((x - 8.0) * 48.0 + (y - 4.0) * 56.0) / (48.0 * 48.0 + 56.0 * 56.0)).clamp(0.0, 1.0);
    let mut base = if t < 0.52 {
        lerp_rgb(BG_TOP, BG_MID, t / 0.52)
    } else {
        lerp_rgb(BG_MID, BG_BOT, (t - 0.52) / 0.48)
    };
    // Subtle inner bevel rim (1.5 px stroke inset by 1 px in 64x64 space).
    let in_outer_rim = inside_rounded_square(x - 0.25, y - 0.25, 63.5, 15.75);
    let in_inner_rim = inside_rounded_square(x - 1.75, y - 1.75, 60.5, 14.25);
    if in_outer_rim && !in_inner_rim {
        let rim_t = ((y - 1.0) / 62.0).clamp(0.0, 1.0);
        if rim_t < 0.5 {
            let alpha = 0.26 * (1.0 - rim_t * 2.0);
            base = lerp_rgb(base, [255.0, 255.0, 255.0], alpha);
        } else {
            let alpha = 0.16 * ((rim_t - 0.5) * 2.0);
            base = lerp_rgb(base, INK, alpha);
        }
    }
    base
}

fn lerp_rgb(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn inside_rounded_square(x: f64, y: f64, size: f64, radius: f64) -> bool {
    if x < 0.0 || y < 0.0 || x > size || y > size {
        return false;
    }
    let cx = x.clamp(radius, size - radius);
    let cy = y.clamp(radius, size - radius);
    let dx = x - cx;
    let dy = y - cy;
    dx * dx + dy * dy <= radius * radius
}

fn inside_polygon(x: f64, y: f64, vertices: &[(f64, f64)]) -> bool {
    let mut inside = false;
    for index in 0..vertices.len() {
        let (x1, y1) = vertices[index];
        let (x2, y2) = vertices[(index + 1) % vertices.len()];
        if (y1 > y) != (y2 > y) {
            let crossing = (x2 - x1) * (y - y1) / (y2 - y1) + x1;
            if x < crossing {
                inside = !inside;
            }
        }
    }
    inside
}

/// Deterministic uncompressed RGBA PNG encoder (no external dependency).
fn png_bytes(pixels: &[[u8; 4]], size: usize) -> Vec<u8> {
    let mut raw = Vec::with_capacity(size * (1 + size * 4));
    for row in pixels.chunks(size) {
        raw.push(0);
        for pixel in row {
            raw.extend_from_slice(pixel);
        }
    }

    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&(size as u32).to_be_bytes());
    header.extend_from_slice(&(size as u32).to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    push_chunk(&mut png, b"IHDR", &header);
    push_chunk(&mut png, b"IDAT", &zlib_stored(&raw));
    push_chunk(&mut png, b"IEND", &[]);
    png
}

fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

/// A zlib stream of stored deflate blocks.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut offset = 0usize;
    loop {
        let length = (data.len() - offset).min(u16::MAX as usize);
        let last = offset + length >= data.len();
        out.push(u8::from(last));
        out.extend_from_slice(&(length as u16).to_le_bytes());
        out.extend_from_slice(&(!(length as u16)).to_le_bytes());
        out.extend_from_slice(&data[offset..offset + length]);
        offset += length;
        if last {
            break;
        }
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

/// Multi-resolution ICO: 16/32/48/64 as 32-bit RGBA BMP entries and 256 as PNG.
fn multi_ico_bytes(large_256: &[[u8; 4]]) -> Vec<u8> {
    let mut entries: Vec<(usize, Vec<u8>)> = Vec::with_capacity(ICO_SIZES.len());
    for size in ICO_SIZES {
        let data = if size == PNG_SIZE {
            png_bytes(large_256, PNG_SIZE)
        } else {
            let pixels = render(size);
            bmp_entry_bytes(&pixels, size)
        };
        entries.push((size, data));
    }

    let header_bytes = 6 + 16 * entries.len();
    let total_image_bytes: usize = entries.iter().map(|(_, data)| data.len()).sum();
    let mut out = Vec::with_capacity(header_bytes + total_image_bytes);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());

    let mut offset = header_bytes as u32;
    for (size, data) in &entries {
        let dim = if *size >= 256 { 0u8 } else { *size as u8 };
        out.push(dim);
        out.push(dim);
        out.push(0);
        out.push(0);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in entries {
        out.extend_from_slice(&data);
    }
    out
}

fn bmp_entry_bytes(pixels: &[[u8; 4]], size: usize) -> Vec<u8> {
    let mut xor = Vec::with_capacity(size * size * 4);
    for row in pixels.chunks(size).rev() {
        for pixel in row {
            xor.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
    let mask_row = size.div_ceil(32) * 4;
    let and_mask = vec![0u8; mask_row * size];

    let mut info = Vec::with_capacity(40);
    info.extend_from_slice(&40u32.to_le_bytes());
    info.extend_from_slice(&(size as i32).to_le_bytes());
    info.extend_from_slice(&((size * 2) as i32).to_le_bytes());
    info.extend_from_slice(&1u16.to_le_bytes());
    info.extend_from_slice(&32u16.to_le_bytes());
    info.extend_from_slice(&0u32.to_le_bytes());
    info.extend_from_slice(&((xor.len() + and_mask.len()) as u32).to_le_bytes());
    info.extend_from_slice(&0u32.to_le_bytes());
    info.extend_from_slice(&0u32.to_le_bytes());
    info.extend_from_slice(&0u32.to_le_bytes());
    info.extend_from_slice(&0u32.to_le_bytes());

    let mut image = Vec::with_capacity(info.len() + xor.len() + and_mask.len());
    image.extend_from_slice(&info);
    image.extend_from_slice(&xor);
    image.extend_from_slice(&and_mask);
    image
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = if crc & 1 == 1 { 0xEDB8_8320 } else { 0 };
            crc = (crc >> 1) ^ mask;
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let mut low = 1u32;
    let mut high = 0u32;
    for byte in data {
        low = (low + u32::from(*byte)) % 65_521;
        high = (high + low) % 65_521;
    }
    (high << 16) | low
}

fn round(value: f64) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}
