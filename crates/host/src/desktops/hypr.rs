//! Hyprland through its own socket, plus the session tools that speak Wayland for us.
//!
//! `grim` captures the screen. The pointer is `zwlr_virtual_pointer_v1`. Text goes through
//! `wtype`'s virtual keyboard. Held keys go through `/dev/uinput` and are released within two
//! seconds. AT-SPI is a separate helper. None of these is a shell the model can name.

use std::io::{Read, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use crate::geometry::Rect;
use serde_json::Value;

use crate::platform::*;
use super::{atspi, session, wayland};

pub struct Hypr {
    socket: PathBuf,
    input: session::Input,
}

impl Hypr {
    pub fn detect() -> Result<Self, String> {
        let runtime = std::env::var("XDG_RUNTIME_DIR").map_err(|_| "XDG_RUNTIME_DIR is not set".to_string())?;
        let signature = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").map_err(|_| "HYPRLAND_INSTANCE_SIGNATURE is not set; this is not a Hyprland session".to_string())?;
        let socket = PathBuf::from(runtime).join("hypr").join(signature).join(".socket.sock");
        if !socket.exists() {
            return Err(format!("Hyprland socket {} does not exist", socket.display()));
        }
        if !session::helpers_dir().join("keys").is_file() {
            return Err("missing keys helper. Rebuild the desktop host with Linux input headers".into());
        }
        // Docker can expose the device node without preserving its per-user ACL.
        std::fs::OpenOptions::new().write(true).open("/dev/uinput")
            .map_err(|e| format!("desktop control requires write access to /dev/uinput: {e}"))?;
        Ok(Self { socket, input: session::Input::default() })
    }

    fn command(&self, text: &str) -> Result<String, String> {
        let mut stream = UnixStream::connect(&self.socket).map_err(|e| format!("Hyprland IPC: {e}"))?;
        stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
        stream.set_write_timeout(Some(Duration::from_millis(250))).map_err(|e| e.to_string())?;
        let mut send = || stream.write_all(text.as_bytes()).map_err(|e| format!("Hyprland IPC write: {e}"));
        if text.starts_with("dispatch ") {
            self.input.while_enabled(send)?;
        } else {
            send()?;
        }
        let mut out = String::new();
        stream.read_to_string(&mut out).map_err(|e| format!("Hyprland IPC read: {e}"))?;
        Ok(out)
    }

    fn json(&self, text: &str) -> Result<Value, String> {
        let out = self.command(text)?;
        serde_json::from_str(&out).map_err(|e| format!("Hyprland returned something other than JSON ({e})"))
    }
}

impl Platform for Hypr {
    fn session_alive(&self) -> bool {
        // A bind-mounted socket stays visible inside Docker after unlink.
        self.socket.metadata().is_ok_and(|info| info.nlink() != 0)
    }

    fn capabilities(&self) -> Capabilities {
        let mut why = Vec::new();
        let screencopy = Command::new("grim").arg("-h").output().is_ok();
        if !screencopy {
            why.push("grim is not installed, so the screen cannot be captured".into());
        }
        let virtual_pointer = session::helpers_dir().join("pointer").is_file();
        if !virtual_pointer {
            why.push("the virtual pointer helper is not built".into());
        }
        let virtual_keyboard = session::which("wtype");
        if !virtual_keyboard {
            why.push("wtype is not available, so text cannot be typed".into());
        }
        let accessibility = session::helpers_dir().join("atspi_tree.py").is_file();
        if !accessibility {
            why.push("AT-SPI helper is missing; inspect will fail and the visual path still works".into());
        }
        Capabilities { screencopy, virtual_pointer, virtual_keyboard, accessibility, why_not: why }
    }

    fn monitors(&self) -> Result<Vec<Monitor>, String> {
        let value = self.json("j/monitors")?;
        let list = value.as_array().ok_or("monitors was not a list")?;
        list.iter().map(parse_monitor).collect()
    }

    fn windows(&self) -> Result<Vec<Window>, String> {
        let value = self.json("j/clients")?;
        let list = value.as_array().ok_or("clients was not a list")?;
        let focused = self.focused().ok().flatten();
        let outputs = self.json("j/monitors")?;
        let monitors = outputs.as_array().ok_or("monitors was not a list")?;
        list.iter().map(|value| parse_window(value, focused.as_deref(), monitors)).collect()
    }

    fn cursor(&self) -> Option<(i32, i32)> {
        let pos = self.json("j/cursorpos").ok()?;
        Some((json_i32(&pos, "x").ok()?, json_i32(&pos, "y").ok()?))
    }

    fn focused(&self) -> Result<Option<String>, String> {
        let value = self.json("j/activewindow")?;
        Ok(value.get("address").and_then(Value::as_str).map(str::to_string).filter(|s| !s.is_empty()))
    }

    fn focus(&self, address: &str) -> Result<(), String> {
        if !address.starts_with("0x") || !address[2..].chars().all(|c| c.is_ascii_hexdigit()) {
            return Err("a window address looks like 0xabc".into());
        }
        // Hyprland 0.57 runs socket commands as Lua. `dispatch focuswindow address:` is not valid there.
        let reply = self.command(&format!("dispatch hl.dsp.focus({{ window = \"address:{address}\" }})"))?;
        if reply.to_ascii_lowercase().contains("ok") || reply.trim().is_empty() {
            let now = self.focused()?;
            if now.as_deref() != Some(address) {
                return Err(format!("focus was sent but the active window is {}", now.unwrap_or_else(|| "none".into())));
            }
            return Ok(());
        }
        Err(format!("Hyprland refused to focus the window: {reply}"))
    }

    fn inspect(&self, address: &str, depth: u32) -> Result<Tree, String> {
        atspi::inspect(self, &self.input, address, depth)
    }

    fn capture(&self, rect: Rect, window: Option<(&str, Rect)>) -> Result<Shot, String> {
        if !self.capabilities().screencopy {
            return Err("grim is not installed".into());
        }
        if let Some((address, bounds)) = window {
            // A screen crop can expose the window behind an animating or translucent client.
            // Never fall back to screen pixels if direct capture is unavailable.
            let mapping = Command::new(session::helpers_dir().join("window")).arg(address)
                .output().map_err(|e| format!("window mapping helper: {e}"))?;
            let id = String::from_utf8_lossy(&mapping.stdout);
            if !mapping.status.success() || id.trim().is_empty() {
                return Err("could not identify this window for direct capture".into());
            }
            for attempt in 0..3 {
                if attempt > 0 { std::thread::sleep(Duration::from_millis(150)); }
                let output = Command::new("timeout").args(["-k", "1", "2", "grim", "-s", "1", "-T", id.trim(), "-"])
                    .output().map_err(|e| format!("grim: {e}"))?;
                let png = output.stdout;
                if !output.status.success() || png.len() < 24 || !png.starts_with(b"\x89PNG\r\n\x1a\n") ||
                    png[16..20] != bounds.width.to_be_bytes() || png[20..24] != bounds.height.to_be_bytes() {
                    continue;
                }
                if rect == bounds { return Ok(Shot { png, rect }); }
                let image = image::load_from_memory(&png).map_err(|e| e.to_string())?;
                let region = image.crop_imm((rect.x - bounds.x) as u32, (rect.y - bounds.y) as u32,
                    rect.width as u32, rect.height as u32);
                let mut bytes = std::io::Cursor::new(Vec::new());
                region.write_to(&mut bytes, image::ImageFormat::Png).map_err(|e| e.to_string())?;
                return Ok(Shot { png: bytes.into_inner(), rect });
            }
            return Err("window capture failed or its size changed; check the window again".into());
        }
        let geom = format!("{},{} {}x{}", rect.x, rect.y, rect.width, rect.height);
        let output = Command::new("timeout").args(["-k", "1", "2", "grim", "-g", &geom, "-"]).output().map_err(|e| format!("grim: {e}"))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(format!("grim failed: {}", err.trim()));
        }
        if output.stdout.len() < 8 || &output.stdout[..8] != b"\x89PNG\r\n\x1a\n" {
            return Err("grim did not return a PNG".into());
        }
        Ok(Shot { png: output.stdout, rect })
    }

    fn pointer(&self, action: Pointer) -> Result<(), String> {
        wayland::pointer(self, &self.input, action)
    }

    fn validate_key(&self, key: &str) -> Result<(), String> {
        wayland::linux_key(key).map(|_| ())
    }

    fn keys(&self, action: Keys) -> Result<(), String> {
        wayland::keys(&self.input, action)
    }

    fn set_text(&self, window: &str, node: &str, text: &str) -> Result<(), String> {
        atspi::set_text(self, &self.input, window, node, text)
    }

    fn invoke(&self, window: &str, node: &str, action: &str) -> Result<(), String> {
        atspi::invoke(self, &self.input, window, node, action)
    }

    fn focused_widget(&self) -> Result<Option<String>, String> {
        atspi::focused_widget(self, &self.input)
    }

    fn enable_input(&self) {
        self.input.enable();
    }

    fn release_all(&self) {
        self.input.interrupt();
    }
}

fn parse_monitor(value: &Value) -> Result<Monitor, String> {
    let name = value.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    if name.is_empty() {
        return Err("a monitor had no name".into());
    }
    Ok(Monitor {
        name,
        rect: Rect {
            x: json_i32(value, "x")?,
            y: json_i32(value, "y")?,
            width: json_i32(value, "width")?,
            height: json_i32(value, "height")?,
        },
        scale: value.get("scale").and_then(Value::as_f64).unwrap_or(1.0),
        transform: json_i32(value, "transform").unwrap_or(0),
        focused: value.get("focused").and_then(Value::as_bool).unwrap_or(false),
    })
}

// A mapped client on a background workspace still reports coordinates. Capturing
// that rectangle would return the window currently occupying it instead.
fn visible(client: &Value, monitors: &[Value]) -> bool {
    if client["mapped"] != true || client["hidden"] == true {
        return false;
    }
    let Some(output) = client["monitor"].as_i64() else { return false };
    let Some(monitor) = monitors.iter().find(|item| item["id"] == output && item["disabled"] != true) else {
        return false;
    };
    if client["pinned"] == true {
        return true;
    }
    let Some(id) = client["workspace"]["id"].as_i64() else { return false };
    id != 0 && (monitor["activeWorkspace"]["id"] == id || monitor["specialWorkspace"]["id"] == id)
}

fn parse_window(value: &Value, focused: Option<&str>, monitors: &[Value]) -> Result<Window, String> {
    let address = value.get("address").and_then(Value::as_str).unwrap_or("").to_string();
    let at = value.get("at").and_then(Value::as_array);
    let size = value.get("size").and_then(Value::as_array);
    let x = i32_field(at.and_then(|a| a.first()))?;
    let y = i32_field(at.and_then(|a| a.get(1)))?;
    let width = i32_field(size.and_then(|a| a.first()))?;
    let height = i32_field(size.and_then(|a| a.get(1)))?;
    Ok(Window {
        // A floating surface covers a tiled one even if the latter has focus.
        // Within each layer we only know which surface has focus.
        stacking: value.get("floating").and_then(Value::as_bool)
            .map(|floating| 2 * i64::from(floating) + i64::from(focused == Some(address.as_str()))),
        focused: focused == Some(address.as_str()),
        address,
        class: value.get("class").and_then(Value::as_str).unwrap_or("").to_string(),
        title: value.get("title").and_then(Value::as_str).unwrap_or("").to_string(),
        rect: Rect { x, y, width, height },
        visible: visible(value, monitors),
    })
}

fn i32_field(value: Option<&Value>) -> Result<i32, String> {
    match value.and_then(Value::as_i64) {
        None => Ok(0),
        Some(number) => i32::try_from(number).map_err(|_| "a window coordinate does not fit".into()),
    }
}

fn json_i32(value: &Value, key: &str) -> Result<i32, String> {
    let number = value.get(key).and_then(Value::as_i64).ok_or_else(|| format!("missing {key}"))?;
    i32::try_from(number).map_err(|_| format!("{key} does not fit"))
}

#[cfg(test)]
mod tests {
    use super::visible;
    use serde_json::json;

    #[test]
    fn only_visible_clients_on_their_own_output_can_be_capture_targets() {
        let monitors = [
            json!({"id": 0, "activeWorkspace": {"id": 1}, "specialWorkspace": {"id": 0}}),
            json!({"id": 1, "activeWorkspace": {"id": 2}, "specialWorkspace": {"id": -99}}),
        ];
        let mut client = json!({"mapped": true, "monitor": 0, "workspace": {"id": 2}});
        assert!(!visible(&client, &monitors));
        client["monitor"] = json!(1);
        assert!(visible(&client, &monitors));
        client["workspace"]["id"] = json!(-99);
        assert!(visible(&client, &monitors));
        client["workspace"] = json!(null);
        assert!(!visible(&client, &monitors));
        client["pinned"] = json!(true);
        assert!(visible(&client, &monitors));
        client["hidden"] = json!(true);
        assert!(!visible(&client, &monitors));
        client["hidden"] = json!(false);
        client["mapped"] = json!(false);
        assert!(!visible(&client, &monitors));
    }
}
