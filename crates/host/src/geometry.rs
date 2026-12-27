//! Logical desktop coordinates for one captured frame.
//!
//! Hyprland already reports a monitor's width and height after rotation, and `grim` returns a
//! picture of that logical rectangle. Normalized coordinates are therefore mapped onto that
//! rectangle. Scale changes the physical buffer size, not the point a click is aimed at.

/// A rectangle in logical desktop pixels. The origin may be negative.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x.saturating_add(self.width) && y < self.y.saturating_add(self.height)
    }

    pub fn normalized(self, x: i32, y: i32) -> Option<(i32, i32)> {
        let axis = |offset: i32, size: i32| {
            let span = i64::from((size - 1).max(1));
            ((i64::from(offset) * 1000 + span / 2) / span) as i32
        };
        self.contains(x, y).then(|| (axis(x - self.x, self.width), axis(y - self.y, self.height)))
    }

    pub fn intersects(self, other: Self) -> bool {
        self.width > 0 && self.height > 0 && other.width > 0 && other.height > 0
            && self.x < other.x.saturating_add(other.width)
            && other.x < self.x.saturating_add(self.width)
            && self.y < other.y.saturating_add(other.height)
            && other.y < self.y.saturating_add(self.height)
    }
}

/// The geometry a screenshot was taken against. `generation` changes when monitors move.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameGeom {
    pub rect: Rect,
    pub scale: f64,
    pub transform: i32,
    pub generation: u64,
}

/// Map a point on the picture the model sees onto a logical desktop pixel.
///
/// `nx` and `ny` are integers from 0 to 1000 inclusive: 0 is the left or top edge of this frame,
/// 1000 is the opposite edge. The result is clamped to a pixel that still belongs to the frame,
/// so the last pixel of one monitor is not the first pixel of the next one.
pub fn map_norm(frame: &FrameGeom, nx: i32, ny: i32) -> Result<(i32, i32), &'static str> {
    if !(0..=1000).contains(&nx) || !(0..=1000).contains(&ny) {
        return Err("coordinates must be integers from 0 to 1000");
    }
    if frame.rect.width <= 0 || frame.rect.height <= 0 {
        return Err("frame has no area");
    }
    if frame.generation == 0 {
        return Err("frame has no geometry generation");
    }
    let x = frame.rect.x + proportion(nx, frame.rect.width);
    let y = frame.rect.y + proportion(ny, frame.rect.height);
    Ok((x, y))
}

/// `n / 1000` of a side, landing on the last pixel when `n` is 1000.
fn proportion(n: i32, length: i32) -> i32 {
    let last = (length - 1) as i64;
    let value = (n as i64 * last + 500) / 1000;
    value as i32
}

/// Where the same logical point sits in the captured buffer. Scale 2 means two buffer pixels per logical pixel.
pub fn logical_to_buffer(frame: &FrameGeom, x: i32, y: i32) -> Result<(i32, i32), &'static str> {
    if frame.scale <= 0.0 {
        return Err("scale must be positive");
    }
    let rel_x = (x - frame.rect.x) as f64 * frame.scale;
    let rel_y = (y - frame.rect.y) as f64 * frame.scale;
    Ok((rel_x.round() as i32, rel_y.round() as i32))
}

/// A sub-rectangle of a frame, in the same 0..=1000 space as a click.
/// `nw` and `nh` are the size, not a second point, and the region has to stay inside the frame.
pub fn map_region(frame: &FrameGeom, nx: i32, ny: i32, nw: i32, nh: i32) -> Result<Rect, &'static str> {
    Region::new(nx, ny, nw, nh)?.map(frame.rect)
}

#[derive(Clone, Copy)]
pub struct Region(Rect);

impl Region {
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Result<Self, &'static str> {
        if !(0..=1000).contains(&x) || !(0..=1000).contains(&y) || !(1..=1000).contains(&width) || !(1..=1000).contains(&height) {
            return Err("region is out of range");
        }
        if x + width > 1000 || y + height > 1000 {
            return Err("region extends outside the frame");
        }
        Ok(Self(Rect { x, y, width, height }))
    }

    pub fn map(self, rect: Rect) -> Result<Rect, &'static str> {
        // Crop boundaries are exclusive at the far edge. A click at 1000 lands on
        // the last pixel, while a crop ending there includes that pixel.
        fn axis(origin: i32, length: i32, start: i32, size: i32) -> Result<(i32, i32), &'static str> {
            if length <= 0 {
                return Err("frame has no area");
            }
            let scale = |n: i32| ((n as i64 * length as i64 + 500) / 1000) as i32;
            let first = scale(start).min(length - 1);
            let end = scale(start + size).max(first + 1);
            Ok((origin.checked_add(first).ok_or("region coordinate overflow")?, end - first))
        }
        let (x, width) = axis(rect.x, rect.width, self.0.x, self.0.width)?;
        let (y, height) = axis(rect.y, rect.height, self.0.y, self.0.height)?;
        Ok(Rect { x, y, width, height })
    }
}

pub fn require_same_generation(frame: u64, current: u64) -> Result<(), &'static str> {
    if frame == current {
        Ok(())
    } else {
        Err("the screen changed since this frame; take another screenshot")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(x: i32, y: i32, w: i32, h: i32, scale: f64, transform: i32) -> FrameGeom {
        FrameGeom { rect: Rect { x, y, width: w, height: h }, scale, transform, generation: 1 }
    }

    #[test]
    fn corners_center_and_edges_stay_inside() {
        let frame = frame(0, 0, 1920, 1080, 1.0, 0);
        assert_eq!(map_norm(&frame, 0, 0).unwrap(), (0, 0));
        assert_eq!(map_norm(&frame, 1000, 1000).unwrap(), (1919, 1079));
        let (x, y) = map_norm(&frame, 500, 500).unwrap();
        assert!(frame.rect.contains(x, y));
        assert!((x - 960).abs() <= 1);
        assert!((y - 540).abs() <= 1);
    }

    #[test]
    fn negative_monitor_origin_is_kept() {
        let frame = frame(-1920, 0, 1920, 1080, 1.0, 0);
        assert_eq!(map_norm(&frame, 0, 0).unwrap(), (-1920, 0));
        assert_eq!(map_norm(&frame, 1000, 0).unwrap(), (-1, 0));
    }

    #[test]
    fn the_shared_edge_does_not_hit_the_next_monitor() {
        let left = frame(0, 0, 1920, 1080, 1.0, 0);
        let right = Rect { x: 1920, y: 0, width: 1920, height: 1080 };
        let (x, y) = map_norm(&left, 1000, 500).unwrap();
        assert!(left.rect.contains(x, y));
        assert!(!right.contains(x, y));
    }

    #[test]
    fn scale_changes_the_buffer_point_not_the_logical_click() {
        for scale in [1.0, 1.25, 2.0] {
            let frame = frame(100, 50, 800, 600, scale, 0);
            let (x, y) = map_norm(&frame, 0, 0).unwrap();
            assert_eq!((x, y), (100, 50));
            let (bx, by) = logical_to_buffer(&frame, x, y).unwrap();
            assert_eq!((bx, by), (0, 0));
            let (x2, y2) = map_norm(&frame, 1000, 1000).unwrap();
            let (bx, by) = logical_to_buffer(&frame, x2, y2).unwrap();
            assert_eq!(bx, ((800 - 1) as f64 * scale).round() as i32);
            assert_eq!(by, ((600 - 1) as f64 * scale).round() as i32);
        }
    }

    #[test]
    fn rotation_uses_the_logical_rectangle_hyprland_reports() {
        // transform 1 is 90 degrees. Hyprland's width and height are already the oriented size.
        let frame = frame(0, 0, 1080, 1920, 1.0, 1);
        assert_eq!(map_norm(&frame, 1000, 1000).unwrap(), (1079, 1919));
    }

    #[test]
    fn a_moved_monitor_rejects_the_old_generation() {
        assert!(require_same_generation(3, 4).is_err());
        assert!(require_same_generation(4, 4).is_ok());
    }

    #[test]
    fn region_edges_include_the_last_pixel() {
        let frame = frame(-1920, 0, 1920, 1080, 1.0, 0);
        assert_eq!(map_region(&frame, 0, 0, 1000, 1000).unwrap(), frame.rect);
        assert_eq!(map_region(&frame, 500, 500, 500, 500).unwrap(), Rect { x: -960, y: 540, width: 960, height: 540 });
    }

    #[test]
    fn a_region_stays_inside_and_rejects_overflow() {
        let frame = frame(10, 20, 1000, 500, 1.0, 0);
        let region = map_region(&frame, 0, 0, 500, 1000).unwrap();
        assert!(frame.rect.contains(region.x, region.y));
        assert!(frame.rect.contains(region.x + region.width - 1, region.y + region.height - 1));
        assert!(map_region(&frame, 900, 0, 200, 10).is_err());
        assert!(map_region(&frame, 0, 0, 0, 10).is_err());
    }

    #[test]
    fn out_of_range_coordinates_are_refused() {
        let frame = frame(0, 0, 100, 100, 1.0, 0);
        assert!(map_norm(&frame, -1, 0).is_err());
        assert!(map_norm(&frame, 1001, 0).is_err());
    }
}
