//! An in-memory desktop used by tests. It records what was asked of it and never touches the session.

use std::sync::{Arc, Mutex};

use crate::geometry::Rect;

use crate::platform::*;

#[derive(Clone)]
pub struct Fake {
    inner: Arc<Mutex<State>>,
}

struct State {
    focused: String,
    text: String,
    submitted: bool,
    log: Vec<String>,
    pressed: Vec<String>,
    tree_gen: u64,
    lose_focus: bool,
    origin_x: i32,
    left_name: String,
}

impl Default for Fake {
    fn default() -> Self { Self::new() }
}

impl Fake {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(State {
                focused: "0xfixture".into(),
                text: String::new(),
                submitted: false,
                log: Vec::new(),
                pressed: Vec::new(),
                tree_gen: 1,
                lose_focus: false,
                origin_x: 100,
                left_name: "LEFT".into(),
            })),
        }
    }

    #[cfg(test)]
    pub(crate) fn change_focus(&self, address: &str) {
        self.inner.lock().unwrap().focused = address.into();
    }

    pub fn log(&self) -> Vec<String> {
        self.inner.lock().unwrap().log.clone()
    }

    #[cfg(test)]
    pub(crate) fn lose_focus_on_text(&self) {
        self.inner.lock().unwrap().lose_focus = true;
    }

    #[cfg(test)]
    pub(crate) fn nudge(&self) {
        self.inner.lock().unwrap().origin_x += 40;
    }

    #[cfg(test)]
    pub(crate) fn move_to(&self, x: i32) {
        self.inner.lock().unwrap().origin_x = x;
    }

    #[cfg(test)]
    pub(crate) fn rename_left(&self, name: &str) {
        self.inner.lock().unwrap().left_name = name.into();
    }
}

impl Platform for Fake {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            screencopy: true,
            virtual_pointer: true,
            virtual_keyboard: true,
            accessibility: true,
            why_not: Vec::new(),
        }
    }

    fn monitors(&self) -> Result<Vec<Monitor>, String> {
        let left_name = self.inner.lock().unwrap().left_name.clone();
        Ok(vec![
            Monitor { name: left_name, rect: Rect { x: 0, y: 0, width: 1920, height: 1080 }, scale: 1.0, transform: 0, focused: true },
            Monitor { name: "RIGHT".into(), rect: Rect { x: 1920, y: 0, width: 1920, height: 1080 }, scale: 1.0, transform: 0, focused: false },
        ])
    }

    fn windows(&self) -> Result<Vec<Window>, String> {
        let state = self.inner.lock().unwrap();
        let focused = state.focused.clone();
        let origin_x = state.origin_x;
        drop(state);
        Ok(vec![Window {
            address: "0xfixture".into(),
            class: "fixture".into(),
            title: "Inventory".into(),
            rect: Rect { x: origin_x, y: 80, width: 640, height: 480 },
            focused: focused == "0xfixture",
            stacking: None,
            visible: true,
        }])
    }

    fn cursor(&self) -> Option<(i32, i32)> { Some((420, 320)) }

    fn focused(&self) -> Result<Option<String>, String> {
        Ok(Some(self.inner.lock().unwrap().focused.clone()))
    }

    fn focus(&self, address: &str) -> Result<(), String> {
        let mut state = self.inner.lock().unwrap();
        if address != "0xfixture" {
            return Err(format!("no window {address}"));
        }
        state.focused = address.to_string();
        state.log.push(format!("focus {address}"));
        Ok(())
    }

    fn inspect(&self, address: &str, _depth: u32) -> Result<Tree, String> {
        if address != "0xfixture" {
            return Err(format!("no window {address}"));
        }
        let state = self.inner.lock().unwrap();
        Ok(Tree {
            generation: state.tree_gen,
            truncated: false,
            nodes: vec![
                Node { id: "field".into(), role: "entry".into(), name: "code".into(), actions: vec!["set-text".into()], editable: true, rect: Rect { x: 120, y: 140, width: 200, height: 32 } },
                Node { id: "submit".into(), role: "push-button".into(), name: "Submit".into(), actions: vec!["press".into()], editable: false, rect: Rect { x: 120, y: 190, width: 80, height: 32 } },
                Node { id: "secret".into(), role: "password".into(), name: "current password".into(), actions: vec![], editable: true, rect: Rect { x: 120, y: 230, width: 200, height: 32 } },
            ],
        })
    }

    fn capture(&self, rect: Rect, _window: Option<(&str, Rect)>) -> Result<Shot, String> {
        self.inner.lock().unwrap().log.push(format!("capture {}x{}", rect.width, rect.height));
        Ok(Shot { png: TINY_PNG.to_vec(), rect })
    }

    fn pointer(&self, action: Pointer) -> Result<(), String> {
        let mut state = self.inner.lock().unwrap();
        match action {
            Pointer::MoveAbsolute { x, y } => state.log.push(format!("move {x},{y}")),
            Pointer::MoveRelative { dx, dy } => state.log.push(format!("rel {dx},{dy}")),
            Pointer::Button { name, down } => {
                state.log.push(format!("button {name} {down}"));
                if down {
                    if !state.pressed.contains(&name) {
                        state.pressed.push(name);
                    }
                } else {
                    state.pressed.retain(|pressed| pressed != &name);
                }
            }
            Pointer::DragAbsolute { name, path, .. } => state.log.push(format!("drag {name} {:?} {:?}", path.start, path.end)),
            Pointer::Drag { name, dx, dy } => state.log.push(format!("drag {name} {dx},{dy}")),
            Pointer::Click { x, y, name, times, .. } => {
                state.log.push(format!("move {x},{y}"));
                for _ in 0..times {
                    state.log.push(format!("button {name} true"));
                    state.log.push(format!("button {name} false"));
                }
            }
            Pointer::Scroll { dx, dy } => state.log.push(format!("scroll {dx},{dy}")),
        }
        Ok(())
    }

    fn validate_key(&self, key: &str) -> Result<(), String> {
        super::wayland::linux_key(key).map(|_| ())
    }

    fn keys(&self, action: Keys) -> Result<(), String> {
        let mut state = self.inner.lock().unwrap();
        match action {
            Keys::Text(text) => {
                state.text.push_str(&text);
                state.log.push(format!("text {text}"));
                if state.lose_focus {
                    state.focused = "other".into();
                }
            }
            Keys::Chord(chord) => state.log.push(format!("chord {chord}")),
            Keys::Tap { key, ms } => state.log.push(format!("tap {key} {ms}")),
            Keys::Hold { key, down } => {
                state.log.push(format!("hold {key} {down}"));
                if down {
                    state.pressed.push(key);
                } else {
                    state.pressed.retain(|pressed| pressed != &key);
                }
            }
        }
        Ok(())
    }

    fn set_text(&self, _window: &str, node: &str, text: &str) -> Result<(), String> {
        let mut state = self.inner.lock().unwrap();
        if node != "field" {
            return Err(format!("{node} is not editable"));
        }
        state.text = text.to_string();
        state.log.push(format!("set-text {text}"));
        Ok(())
    }

    fn invoke(&self, _window: &str, node: &str, action: &str) -> Result<(), String> {
        let mut state = self.inner.lock().unwrap();
        if node == "submit" && action == "press" {
            if state.submitted {
                return Err("already submitted".into());
            }
            state.submitted = true;
            let text = state.text.clone();
            state.log.push(format!("submit {text}"));
            return Ok(());
        }
        Err(format!("{node} has no action {action}"))
    }

    fn focused_widget(&self) -> Result<Option<String>, String> {
        let state = self.inner.lock().unwrap();
        Ok((state.focused == "0xfixture").then(|| "code".to_string()))
    }

    fn release_all(&self) {
        let mut state = self.inner.lock().unwrap();
        state.pressed.clear();
        state.log.push("release-all".into());
    }
}

/// Synthetic red pixel for the complete PNG to JPEG path.
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d,
    0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
    0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53, 0xde, 0x00, 0x00, 0x00,
    0x0c, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92, 0xef, 0x00, 0x00, 0x00,
    0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];
