//! Draw on the resized copy only. Marks never become part of the desktop.
use image::{Rgb, RgbImage};
use serde_json::Value;

const CYAN: Rgb<u8> = Rgb([0, 230, 255]);
const ORANGE: Rgb<u8> = Rgb([255, 104, 0]);

fn pixel(n: u32, length: u32) -> u32 {
    (n * (length - 1) + 500) / 1000
}

// Small decimal labels without a dependency on fonts installed in the container.
fn label(image: &mut RgbImage, x: u32, y: u32, number: usize, color: Rgb<u8>, scale: u32) {
    const DIGITS: [[u8; 5]; 10] = [
        [7,5,5,5,7], [2,6,2,2,7], [7,1,7,4,7], [7,1,7,1,7], [5,5,7,1,1],
        [7,4,7,1,7], [7,4,7,5,7], [7,1,2,2,2], [7,5,7,5,7], [7,5,7,1,7],
    ];
    let text = number.to_string();
    let width = text.len() as u32 * 8 + 2;
    for dy in 0..14 * scale {
        for dx in 0u32..width * scale {
            let (col_x, row) = (dx / scale, dy / scale);
            let digit = (text.as_bytes()[(col_x.saturating_sub(2) / 8) as usize] - b'0') as usize;
            let col = col_x.saturating_sub(2u32) % 8;
            let ink = col_x >= 2 && col < 6 && (2..12).contains(&row)
                && DIGITS[digit][(row as usize - 2) / 2] & (4 >> (col / 2)) != 0;
            image.put_pixel(x + dx, y + dy, if ink { color } else { Rgb([10, 22, 32]) });
        }
    }
}

fn grid(image: &mut RgbImage) {
    let (w, h) = image.dimensions();
    let step = if w >= 320 && h >= 160 { 1 } else { 2 };
    for n in (step..10).step_by(step as usize) {
        let x = pixel(n * 100, w);
        let y = pixel(n * 100, h);
        for (i, j) in (0..w).map(|i| (i, y)).chain((0..h).map(|j| (x, j))) {
            if (i + j) % 6 < 3 {
                let p = image.get_pixel_mut(i, j);
                for (channel, tint) in p.0.iter_mut().zip(CYAN.0) {
                    *channel = ((u16::from(*channel) + u16::from(tint)) / 2) as u8;
                }
            }
        }
    }
    if w >= 160 && h >= 80 {
        for n in (step..10).step_by(step as usize) {
            let x = pixel(n * 100, w);
            let y = pixel(n * 100, h);
            label(image, x - 13, 0, n as usize * 100, CYAN, 1);
            label(image, 0, y - 7, n as usize * 100, CYAN, 1);
        }
    }
}

fn draw_mark(image: &mut RgbImage, mark: &Value) {
    let Some(id @ 1..=99) = mark["id"].as_u64() else { return };
    let (w,h) = image.dimensions();
    if w < 18 || h < 14 { return; }
    let bounds = &mark["bounds"];
    let edge = |key: &str, size| pixel(bounds[key].as_u64().unwrap_or(0).min(1000) as u32, size);
    let left = edge("left", w).saturating_sub(3);
    let right = (edge("right", w) + 3).min(w - 1);
    let top = edge("top", h).saturating_sub(3);
    let bottom = (edge("bottom", h) + 3).min(h - 1);
    let color = Rgb([255, 215, 54]);
    for x in left..=right {
        image.put_pixel(x, top, color);
        image.put_pixel(x, bottom, color);
    }
    for y in top..=bottom {
        image.put_pixel(left, y, color);
        image.put_pixel(right, y, color);
    }
    let scale = if mark["source"] == "tile" && w >= 36 && h >= 28 { 2 } else { 1 };
    let width = if id < 10 { 10 } else { 18 } * scale;
    let x = left.saturating_sub(width).min(w-width);
    let y = if scale == 2 { ((top + bottom) / 2).saturating_sub(14) } else { top };
    label(image, x, y.min(h-14*scale), id as usize, color, scale);
}

pub(super) fn draw(image: &mut RgbImage, frame: &Value) {
    if frame["grid"] == true { grid(image); }
    if let Some(marks) = frame["marks"].as_array() {
        for mark in marks { draw_mark(image, mark); }
    }
    for (field, color, radius) in [("cursor", CYAN, 22), ("last_click", ORANGE, 14)] {
        if field == "cursor" && frame["show_cursor"] != true { continue; }
        let point = &frame[field];
        let (Some(x), Some(y)) = (point["x"].as_u64(), point["y"].as_u64()) else { continue };
        if x > 1000 || y > 1000 { continue; }
        let x = pixel(x as u32, image.width()) as i32;
        let y = pixel(y as u32, image.height()) as i32;
        let thickness = if field == "cursor" { 7 } else { 3 };
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                let d = dx * dx + dy * dy;
                if d > radius * radius || d < (radius - thickness) * (radius - thickness) { continue; }
                if let Some(p) = image.get_pixel_mut_checked((x + dx) as u32, (y + dy) as u32) {
                    *p = if d > (radius - 1) * (radius - 1) { Rgb([0,0,0]) } else { color };
                }
            }
        }
    }
}
