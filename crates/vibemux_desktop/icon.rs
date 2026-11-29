//! The window icon.
//!
//! Renders the refined VibeMux mark: a warm obsidian squircle with a subtle
//! terracotta ambient glow, SDF glass bevel rim, sculpted rounded-cap
//! terracotta outer "V", warm ivory inner converging chevron, and amber
//! focal node — matching `crates/vibemux_web/web/public/vibemux_icon.svg`.
//! Produces a 256x256 PNG and a multi-resolution ICO (16, 32, 48, 64, 256)
//! deterministically with zero external image library dependencies.

use std::fs;
use std::io;
use std::path::Path;

const PNG_SIZE: usize = 256;
const ICO_SIZES: [usize; 5] = [16, 32, 48, 64, 256];
const SUPERSAMPLE: usize = 2;

/// Writes `icon.png` (256x256) and `icon.ico` (16/32/48/64/256) into `directory`.
pub fn write_icons(directory: &Path) -> io::Result<()> {
    fs::create_dir_all(directory)?;
    let large = render(PNG_SIZE);
    fs::write(directory.join("icon.png"), png_bytes(&large, PNG_SIZE))?;
    fs::write(directory.join("icon.ico"), multi_ico_bytes(&large))?;
    Ok(())
}

fn clamp01(v: f64) -> f64 {
    v.clamp(0.0, 1.0)
}

fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = clamp01((x - edge0) / (edge1 - edge0));
    t * t * (3.0 - 2.0 * t)
}

fn lerp3(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    let t = clamp01(t);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn sd_rounded_box(px: f64, py: f64, cx: f64, cy: f64, hx: f64, hy: f64, r: f64) -> f64 {
    let qx = (px - cx).abs() - hx + r;
    let qy = (py - cy).abs() - hy + r;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

fn sd_segment(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let (pax, pay, bax, bay) = (px - ax, py - ay, bx - ax, by - ay);
    let h = clamp01((pax * bax + pay * bay) / (bax * bax + bay * bay));
    (pax - bax * h).hypot(pay - bay * h)
}

fn render(size: usize) -> Vec<[u8; 4]> {
    let scale = 64.0 / size as f64;
    let ss = if size <= 32 { 4 } else { SUPERSAMPLE };
    let n = (ss * ss) as f64;
    let mut pixels = Vec::with_capacity(size * size);
    for py in 0..size {
        for px in 0..size {
            let mut sum = [0.0f64; 3];
            let mut a_sum = 0.0f64;
            for sy in 0..ss {
                for sx in 0..ss {
                    let x = (px as f64 + (sx as f64 + 0.5) / ss as f64) * scale;
                    let y = (py as f64 + (sy as f64 + 0.5) / ss as f64) * scale;
                    let (rgb, alpha) = sample_pixel(x, y);
                    if alpha <= 0.0 {
                        continue;
                    }
                    sum[0] += rgb[0] * alpha;
                    sum[1] += rgb[1] * alpha;
                    sum[2] += rgb[2] * alpha;
                    a_sum += alpha;
                }
            }
            let a = a_sum / n;
            if a <= 1e-4 {
                pixels.push([0, 0, 0, 0]);
            } else {
                pixels.push([
                    round(sum[0] / a_sum),
                    round(sum[1] / a_sum),
                    round(sum[2] / a_sum),
                    round(a * 255.0),
                ]);
            }
        }
    }
    pixels
}

fn sample_pixel(x: f64, y: f64) -> ([f64; 3], f64) {
    let d_box = sd_rounded_box(x, y, 32.0, 32.0, 32.0, 32.0, 15.5);
    if d_box > 0.6 {
        return ([0.0; 3], 0.0);
    }
    let cov = 1.0 - smoothstep(-0.45, 0.45, d_box);

    let t_bg = clamp01(((x - 6.0) * 0.45 + (y - 4.0) * 0.85) / 68.0);
    let mut rgb = lerp3([47.0, 44.0, 40.0], [21.0, 19.5, 18.0], t_bg);

    let dist_glow = ((x - 32.0) * 0.9).hypot((y - 34.0) * 1.05);
    let glow = (-(dist_glow * dist_glow) / (2.0 * 18.5 * 18.5)).exp();
    rgb = lerp3(rgb, [217.0, 119.0, 87.0], 0.22 * glow);

    let top_wash = (-((y - 4.0) * (y - 4.0)) / (2.0 * 14.0 * 14.0)).exp();
    rgb = lerp3(rgb, [255.0, 248.0, 240.0], 0.05 * top_wash);

    let rim_mask = smoothstep(-2.0, -1.1, d_box) * (1.0 - smoothstep(-0.5, 0.1, d_box));
    if rim_mask > 0.0 {
        let rim_t = clamp01(y / 64.0);
        if rim_t < 0.55 {
            rgb = lerp3(
                rgb,
                [255.0, 250.0, 244.0],
                0.20 * (1.0 - rim_t / 0.55) * rim_mask,
            );
        } else {
            rgb = lerp3(
                rgb,
                [8.0, 7.0, 6.0],
                0.35 * ((rim_t - 0.55) / 0.45) * rim_mask,
            );
        }
    }

    let d_outer_sh = sd_segment(x, y - 1.6, 14.5, 17.5, 32.0, 48.0).min(sd_segment(
        x,
        y - 1.6,
        49.5,
        17.5,
        32.0,
        48.0,
    )) - 4.35;
    rgb = lerp3(
        rgb,
        [8.0, 6.0, 5.0],
        0.42 * (1.0 - smoothstep(-0.5, 3.2, d_outer_sh)),
    );

    let d_outer = sd_segment(x, y, 14.5, 17.5, 32.0, 48.0)
        .min(sd_segment(x, y, 49.5, 17.5, 32.0, 48.0))
        - 4.35;
    let a_outer = 1.0 - smoothstep(-0.55, 0.55, d_outer);
    if a_outer > 0.0 {
        let t_v = clamp01((y - 13.0) / 39.0);
        let mut v_col = lerp3([242.0, 152.0, 114.0], [201.0, 96.0, 62.0], t_v);
        let hl = smoothstep(-4.4, -1.2, d_outer) * (1.0 - t_v * 0.65);
        v_col = lerp3(v_col, [255.0, 224.0, 206.0], 0.14 * hl);
        rgb = lerp3(rgb, v_col, a_outer);
    }

    let d_in_sh = sd_segment(x, y - 1.1, 24.4, 17.5, 32.0, 31.6).min(sd_segment(
        x,
        y - 1.1,
        39.6,
        17.5,
        32.0,
        31.6,
    )) - 2.65;
    rgb = lerp3(
        rgb,
        [10.0, 8.0, 7.0],
        0.30 * (1.0 - smoothstep(-0.4, 2.2, d_in_sh)),
    );

    let d_inner = sd_segment(x, y, 24.4, 17.5, 32.0, 31.6)
        .min(sd_segment(x, y, 39.6, 17.5, 32.0, 31.6))
        - 2.65;
    let a_inner = 1.0 - smoothstep(-0.55, 0.55, d_inner);
    if a_inner > 0.0 {
        let iv_col = lerp3(
            [252.0, 250.0, 246.0],
            [229.0, 224.0, 214.0],
            clamp01((y - 14.0) / 21.0),
        );
        rgb = lerp3(rgb, iv_col, a_inner);
    }

    let d_node = (x - 32.0).hypot(y - 17.5) - 2.35;
    let a_node = 1.0 - smoothstep(-0.55, 0.55, d_node);
    if a_node > 0.0 {
        rgb = lerp3(rgb, [242.0, 184.0, 122.0], a_node);
    }

    (rgb, cov)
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
