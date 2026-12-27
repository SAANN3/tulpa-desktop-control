use crate::geometry::Rect;
use serde_json::{json, Value};

#[derive(Clone, Debug)]
pub struct Capabilities {
    pub screencopy: bool,
    pub virtual_pointer: bool,
    pub virtual_keyboard: bool,
    pub accessibility: bool,
    pub why_not: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Window {
    pub address: String,
    pub class: String,
    pub title: String,
    pub rect: Rect,
    pub focused: bool,
    /// Larger ranks cover smaller ones. Equal or unknown ranks cannot prove a clear view.
    pub stacking: Option<i64>,
    /// Include visible occluders even when the caller cannot access them.
    pub visible: bool,
}

#[derive(Clone, Debug)]
pub struct Monitor {
    pub name: String,
    pub rect: Rect,
    pub scale: f64,
    pub transform: i32,
    pub focused: bool,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub id: String,
    pub role: String,
    pub name: String,
    pub actions: Vec<String>,
    pub editable: bool,
    /// Logical bounds relative to the window. Zero area means unknown.
    pub rect: Rect,
}

#[derive(Clone, Debug)]
pub struct Tree {
    pub generation: u64,
    pub nodes: Vec<Node>,
    pub truncated: bool,
}

pub struct Shot {
    pub png: Vec<u8>,
    pub rect: Rect,
}

pub struct DragPath {
    pub start: (i32, i32),
    pub end: (i32, i32),
}

pub enum Pointer {
    DragAbsolute { name: String, path: DragPath, region: Rect },
    MoveAbsolute { x: i32, y: i32 },
    MoveRelative { dx: i32, dy: i32 },
    Button { name: String, down: bool },
    /// Press, move and release on one virtual pointer. A later move is a new device, which
    /// comes up with the button already released, so it cannot continue a drag.
    Drag { name: String, dx: i32, dy: i32 },
    /// Move and click on one virtual pointer. Separate processes create separate devices,
    /// and a grabbed pointer (SDL relative mode) ignores a button from a device that never moved.
    Click { x: i32, y: i32, window_region: Option<Rect>, name: String, times: u8 },
    Scroll { dx: i32, dy: i32 },
}

pub enum Keys {
    Text(String),
    Chord(String),
    Hold { key: String, down: bool },
    /// Press, wait, and release inside one process so the key does not come up early.
    Tap { key: String, ms: u64 },
}

pub trait Platform: Send + Sync {
    /// A managed host must release the desktop when its graphical session ends.
    fn session_alive(&self) -> bool { true }
    fn capabilities(&self) -> Capabilities;
    fn monitors(&self) -> Result<Vec<Monitor>, String>;
    fn windows(&self) -> Result<Vec<Window>, String>;
    /// Global logical position, when the compositor exposes it.
    fn cursor(&self) -> Option<(i32, i32)> { None }
    fn focused(&self) -> Result<Option<String>, String>;
    fn focus(&self, address: &str) -> Result<(), String>;
    fn inspect(&self, address: &str, depth: u32) -> Result<Tree, String>;
    fn capture(&self, rect: Rect, window: Option<(&str, Rect)>) -> Result<Shot, String>;
    fn pointer(&self, action: Pointer) -> Result<(), String>;
    /// Pure preflight for timed key presses, before any batch effect lands.
    fn validate_key(&self, key: &str) -> Result<(), String>;
    fn keys(&self, action: Keys) -> Result<(), String>;
    fn set_text(&self, window: &str, node: &str, text: &str) -> Result<(), String>;
    fn invoke(&self, window: &str, node: &str, action: &str) -> Result<(), String>;
    fn enable_input(&self) {}
    fn release_all(&self);
    /// The widget that would receive typed text, when the platform can name it.
    /// `Ok(None)` means the platform has no such check; typing then stays unconfirmed.
    fn focused_widget(&self) -> Result<Option<String>, String> {
        Ok(None)
    }
}

pub fn windows_json(caps: &Capabilities, monitors: &[Monitor], windows: &[Window], focused: Option<&str>) -> Value {
    json!({
        "capabilities": {
            "screencopy": caps.screencopy,
            "virtual_pointer": caps.virtual_pointer,
            "virtual_keyboard": caps.virtual_keyboard,
            "accessibility": caps.accessibility,
            "unavailable": caps.why_not,
        },
        "monitors": monitors.iter().map(|m| json!({
            "name": m.name, "x": m.rect.x, "y": m.rect.y,
            "width": m.rect.width, "height": m.rect.height,
            "scale": m.scale, "transform": m.transform, "focused": m.focused,
        })).collect::<Vec<_>>(),
        "windows": windows.iter().map(|w| json!({
            "address": w.address, "class": w.class, "title": w.title, "focused": w.focused,
            "x": w.rect.x, "y": w.rect.y, "width": w.rect.width, "height": w.rect.height,
        })).collect::<Vec<_>>(),
        "focused": focused,
        "actions": ["computer.windows", "computer.inspect", "computer.screenshot", "computer.focus", "computer.click", "computer.keyboard", "computer.mouse", "computer.drag", "computer.actions"],
    })
}
