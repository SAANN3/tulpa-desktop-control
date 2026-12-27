use super::{Bounds, Rect};

// Group dense patches rather than individual pixels so thin outlines between
// stacked objects do not pull the target center into a covered region.
const CELL: usize = 6;

pub(super) fn detect(img: &image::RgbImage) -> Vec<(Bounds, &'static str)> {
    let (w, h) = img.dimensions();
    let frame = Rect {
        x: 0,
        y: 0,
        width: w as i32,
        height: h as i32,
    };
    let stride = w as usize / CELL + 2;
    let mut mask = vec![false; stride * (h as usize / CELL + 2)];
    for y in 0..h as usize / CELL {
        for x in 0..w as usize / CELL {
            let mut count = 0;
            for dy in 0..CELL {
                for dx in 0..CELL {
                    let [r, g, b] = img
                        .get_pixel((x * CELL + dx) as u32, (y * CELL + dy) as u32)
                        .0;
                    if r.min(g).min(b) >= 200 {
                        count += 1;
                    }
                }
            }
            mask[(y + 1) * stride + x + 1] = count >= 27;
        }
    }
    // Bridge small gaps from printed glyphs, keeping the outer borders intact.
    for row in mask.chunks_exact_mut(stride) {
        let mut previous = None;
        for i in 0..row.len() {
            if row[i] {
                if let Some(left) = previous {
                    if i - left <= 7 {
                        row[left..i].fill(true);
                    }
                }
                previous = Some(i);
            }
        }
    }
    // Drop isolated one-cell vertical borders before finding components.
    for i in stride..mask.len() - stride {
        if !mask[i - 1] && !mask[i + 1] {
            mask[i] = false;
        }
    }
    let mut result = Vec::new();
    let mut stack = Vec::new();
    for start in 0..mask.len() {
        if !std::mem::take(&mut mask[start]) {
            continue;
        }
        stack.push(start);
        let (mut l, mut r, mut t, mut b) = (
            start % stride,
            start % stride,
            start / stride,
            start / stride,
        );
        let mut area = 0;
        while let Some(i) = stack.pop() {
            area += 1;
            l = l.min(i % stride);
            r = r.max(i % stride);
            t = t.min(i / stride);
            b = b.max(i / stride);
            for j in [i - 1, i + 1, i - stride, i + stride] {
                if std::mem::take(&mut mask[j]) {
                    stack.push(j);
                }
            }
        }
        let (width, height) = (r - l + 1, b - t + 1);
        if width.min(height) < 4
            || width.max(height) > 3 * width.min(height)
            || area * 3 < width * height
        {
            continue;
        }
        let rect = Rect {
            x: ((l - 1) * CELL) as i32,
            y: ((t - 1) * CELL) as i32,
            width: (width * CELL) as i32,
            height: (height * CELL) as i32,
        };
        if rect.width <= frame.width / 2 && rect.height <= frame.height / 2 {
            if let Some(bounds) = Bounds::inside(frame, rect) {
                result.push((bounds, ink(img, rect)));
            }
        }
    }
    result.sort_by_key(|(b, _)| b.center());
    result
}

fn ink(img: &image::RgbImage, rect: Rect) -> &'static str {
    let mut red = 0;
    let mut dark = 0;
    for y in rect.y..rect.y + rect.height {
        for x in rect.x..rect.x + rect.width {
            let [r, g, b] = img.get_pixel(x as u32, y as u32).0;
            if r > 150 && g < 110 && b < 110 {
                red += 1;
            }
            if r.max(g).max(b) < 110 {
                dark += 1;
            }
        }
    }
    let minimum = rect.width * rect.height / 40;
    if red > minimum && red > 2 * dark {
        "red on light"
    } else if dark > minimum && dark > 2 * red {
        "dark on light"
    } else {
        "light tile"
    }
}

#[test]
fn thin_borders_above_a_tile_do_not_shift_its_center() {
    let mut img = image::RgbImage::new(240, 180);
    for (x, y, pixel) in img.enumerate_pixels_mut() {
        if (30..90).contains(&x) && ((24..150).contains(&y) && x < 36 || (78..150).contains(&y))
            || (144..204).contains(&x) && (36..96).contains(&y)
        {
            *pixel = image::Rgb([255; 3]);
        }
    }
    let tiles = detect(&img);
    assert_eq!(tiles.len(), 2);
    assert!(tiles[0].0.center().1 > 600);
    assert!(tiles[1].0.center().0 > 700);
}
