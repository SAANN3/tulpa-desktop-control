//! Input shared by compositors supporting the Wayland virtual pointer and keyboard helpers.
use super::session;
use crate::geometry::Rect;
use crate::platform::{Keys, Platform, Pointer};

pub(super) fn pointer(
    platform: &dyn Platform,
    input: &session::Input,
    action: Pointer,
) -> Result<(), String> {
    match action {
        Pointer::MoveAbsolute { x, y } => {
            let (min_x, min_y, width, height) = extents(platform)?;
            let sx = (x - min_x).max(0).to_string();
            let sy = (y - min_y).max(0).to_string();
            session::pointer(
                input,
                &["abs", &sx, &sy, &width.to_string(), &height.to_string()],
            )
        }
        Pointer::MoveRelative { dx, dy } => {
            let (min_x, min_y, width, height) = extents(platform)?;
            let mut args = Vec::new();
            if let Some(address) = platform.focused()? {
                if let Some(window) = platform
                    .windows()?
                    .into_iter()
                    .find(|window| window.address == address)
                {
                    let x = (window.rect.x + window.rect.width / 2 - min_x)
                        .max(0)
                        .to_string();
                    let y = (window.rect.y + window.rect.height / 2 - min_y)
                        .max(0)
                        .to_string();
                    args.extend([x, y, width.to_string(), height.to_string()]);
                }
            }
            // A new virtual pointer is not inside the grabbed window until it moves once.
            let dxs = dx.to_string();
            let dys = dy.to_string();
            let mut owned = Vec::new();
            if args.len() == 4 {
                owned.push("abs".into());
                owned.extend(args);
            }
            owned.push("rel".into());
            owned.push(dxs);
            owned.push(dys);
            let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
            session::pointer(input, &refs)
        }
        Pointer::Button { name, down } => {
            let code = linux_button(&name)?.to_string();
            session::pointer(input, &[if down { "down" } else { "up" }, &code])
        }
        Pointer::DragAbsolute { name, path, region } => {
            let bounds = extents(platform)?;
            let (x, y) = path.start;
            let (tx, ty) = path.end;
            let code = linux_button(&name)?.to_string();
            let mut owned = approach(bounds, x, y, Some(region));
            owned.extend(["down".into(), code.clone()]);
            // Let the client start its drag before crossing the drop target.
            for i in 1..=12 {
                let px = x + (tx - x) * i / 12;
                let py = y + (ty - y) * i / 12;
                owned.extend(["tick".into(), "abs".into(), (px - bounds.0).to_string(),
                    (py - bounds.1).to_string(), bounds.2.to_string(), bounds.3.to_string()]);
            }
            owned.extend(["tick".into(), "up".into(), code]);
            let refs: Vec<_> = owned.iter().map(String::as_str).collect();
            session::pointer(input, &refs)
        }
        Pointer::Click { x, y, window_region, name, times } => {
            let code = linux_button(&name)?.to_string();
            let mut owned = approach(extents(platform)?, x, y, window_region);
            for _ in 0..times.max(1) {
                owned.push("down".into());
                owned.push(code.clone());
                owned.push("up".into());
                owned.push(code.clone());
            }
            let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
            session::pointer(input, &refs)
        }
        Pointer::Drag { name, dx, dy } => {
            let code = linux_button(&name)?.to_string();
            session::pointer(
                input,
                &[
                    "down",
                    &code,
                    "rel",
                    &dx.to_string(),
                    &dy.to_string(),
                    "up",
                    &code,
                ],
            )
        }
        Pointer::Scroll { dx, dy } => {
            let dxs = dx.clamp(-20, 20).to_string();
            let dys = dy.clamp(-20, 20).to_string();
            let mut owned = Vec::new();
            if dx != 0 {
                owned.push("scrollx".into());
                owned.push(dxs);
            }
            if dy != 0 {
                owned.push("scroll".into());
                owned.push(dys);
            }
            if owned.is_empty() {
                return Ok(());
            }
            let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
            session::pointer(input, &refs)
        }
    }
}

pub(super) fn keys(input: &session::Input, action: Keys) -> Result<(), String> {
    match action {
        Keys::Text(text) => session::type_text(input, &text),
        Keys::Chord(chord) => session::chord(input, &chord),
        Keys::Tap { key, ms } => {
            let code = linux_key(&key)?.to_string();
            let ms = ms.min(2000).to_string();
            session::keys(input, &["hold", &code, &ms])
        }
        Keys::Hold { key, down } => {
            let code = linux_key(&key)?.to_string();
            session::keys(input, &[if down { "down" } else { "up" }, &code])
        }
    }
}

fn approach(bounds: (i32, i32, i32, i32), x: i32, y: i32, window_region: Option<Rect>) -> Vec<String> {
    let (min_x, min_y, width, height) = bounds;
    let sx = (x - min_x).max(0).to_string();
    let sy = (y - min_y).max(0).to_string();
    let mut owned = Vec::new();
    // Hyprland can suppress a repeated absolute position after focus warps
    // the cursor. GTK then receives the press at its previous position.
    if let Some(px) = window_region.and_then(|rect| adjacent_x(rect, x, y)) {
        owned.extend(["abs".into(), (px - min_x).to_string(), sy.clone(), width.to_string(), height.to_string()]);
    }
    // Relative motion makes this device the one a captured pointer (SDL) listens to.
    owned.extend([
        "abs".into(),
        sx,
        sy,
        width.to_string(),
        height.to_string(),
        "rel".into(),
        "0".into(),
        "0".into(),
    ]);
    owned
}

fn adjacent_x(region: Rect, x: i32, y: i32) -> Option<i32> {
    [x.saturating_add(1), x.saturating_sub(1)].into_iter()
        .find(|&px| px != x && region.contains(px, y))
}

fn extents(platform: &dyn Platform) -> Result<(i32, i32, i32, i32), String> {
    let monitors = platform.monitors()?;
    let min_x = monitors
        .iter()
        .map(|monitor| monitor.rect.x)
        .min()
        .unwrap_or(0);
    let min_y = monitors
        .iter()
        .map(|monitor| monitor.rect.y)
        .min()
        .unwrap_or(0);
    let max_x = monitors
        .iter()
        .map(|monitor| monitor.rect.x + monitor.rect.width)
        .max()
        .unwrap_or(0);
    let max_y = monitors
        .iter()
        .map(|monitor| monitor.rect.y + monitor.rect.height)
        .max()
        .unwrap_or(0);
    Ok((min_x, min_y, (max_x - min_x).max(1), (max_y - min_y).max(1)))
}

fn linux_button(name: &str) -> Result<u32, String> {
    match name {
        "left" => Ok(272),
        "right" => Ok(273),
        "middle" => Ok(274),
        other => Err(format!("unknown button {other}")),
    }
}

pub(super) fn linux_key(name: &str) -> Result<u32, String> {
    match name.to_ascii_lowercase().as_str() {
        "w" | "key_w" => Ok(17),
        "a" | "key_a" => Ok(30),
        "s" | "key_s" => Ok(31),
        "d" | "key_d" => Ok(32),
        "enter" | "return" => Ok(28),
        "escape" | "esc" => Ok(1),
        "pageup" | "page_up" | "pgup" => Ok(104),
        "pagedown" | "page_down" | "pgdn" => Ok(109),
        "home" => Ok(102),
        "end" => Ok(107),
        "up" | "arrowup" => Ok(103),
        "down" | "arrowdown" => Ok(108),
        "left" | "arrowleft" => Ok(105),
        "right" | "arrowright" => Ok(106),
        "tab" => Ok(15),
        "backspace" => Ok(14),
        "delete" => Ok(111),
        "0" => Ok(11),
        digit if digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit() => Ok(u32::from(digit.as_bytes()[0] - b'0') + 1),
        "space" => Ok(57),
        other => Err(format!("unknown key {other}")),
    }
}

#[test]
fn pointer_approach_stays_inside_the_window_crop() {
    let region = Rect { x: -3, y: 2, width: 3, height: 5 };
    assert_eq!(adjacent_x(region, -3, 2), Some(-2));
    assert_eq!(adjacent_x(region, -1, 6), Some(-2));
    assert_eq!(adjacent_x(Rect { width: 1, ..region }, -3, 2), None);
}
