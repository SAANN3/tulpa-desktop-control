//! Who may drive the desktop, and which observation an action is still allowed to use.
//!
//! Access is not issued per user: while the plugin is enabled every Tulpa user may act,
//! and a per-chat session keeps each chat's screenshots and element refs honest. An
//! emergency stop still drops every held button.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rights {
    pub tree: bool,
    pub shot: bool,
    pub mouse: bool,
    pub keyboard: bool,
}

impl Rights {
    pub const fn none() -> Self {
        Self { tree: false, shot: false, mouse: false, keyboard: false }
    }

    pub const fn all() -> Self {
        Self { tree: true, shot: true, mouse: true, keyboard: true }
    }

    pub fn allows(self, right: Right) -> bool {
        match right {
            Right::Tree => self.tree,
            Right::Shot => self.shot,
            Right::Mouse => self.mouse,
            Right::Keyboard => self.keyboard,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Right {
    Tree,
    Shot,
    Mouse,
    Keyboard,
}

/// Each (user, chat) pair owns a session id. A chat's frames and element refs carry it,
/// so a screenshot or ref produced by another chat is refused cleanly instead of being
/// reused across chats.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gate {
    sessions: HashMap<(i64, i64), u64>,
    pressed: Vec<String>,
    next_session: u64,
}

impl Gate {
    pub fn closed() -> Self {
        Self { sessions: HashMap::new(), pressed: Vec::new(), next_session: 1 }
    }

    pub fn authorize(&mut self, user_id: i64, chat_id: i64) -> u64 {
        let session = self.sessions.entry((user_id, chat_id)).or_insert(0);
        if *session == 0 {
            self.next_session = self.next_session.saturating_add(1);
            *session = self.next_session;
        }
        *session
    }

    pub fn press(&mut self, name: impl Into<String>) {
        let name = name.into();
        if !self.pressed.contains(&name) {
            self.pressed.push(name);
        }
    }

    pub fn release(&mut self, name: &str) {
        self.pressed.retain(|pressed| pressed != name);
    }

    /// Drops every held button.
    pub fn emergency_stop(&mut self) {
        self.pressed.clear();
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeRef {
    pub user_id: i64,
    pub chat_id: i64,
    pub session: u64,
    pub window: String,
    pub tree_gen: u64,
    pub node: String,
}

pub fn encode_ref(node: &NodeRef) -> String {
    format!("r1|{}|{}|{}|{}|{}|{}", node.user_id, node.chat_id, node.session, node.window, node.tree_gen, node.node)
}

pub fn decode_ref(text: &str) -> Result<NodeRef, &'static str> {
    let mut parts = text.split('|');
    if parts.next() != Some("r1") {
        return Err("not a desktop element ref");
    }
    let user_id = parts.next().and_then(|p| p.parse().ok()).ok_or("broken element ref")?;
    let chat_id = parts.next().and_then(|p| p.parse().ok()).ok_or("broken element ref")?;
    let session = parts.next().and_then(|p| p.parse().ok()).ok_or("broken element ref")?;
    let window = parts.next().ok_or("broken element ref")?.to_string();
    let tree_gen = parts.next().and_then(|p| p.parse().ok()).ok_or("broken element ref")?;
    let node = parts.next().ok_or("broken element ref")?.to_string();
    if parts.next().is_some() || window.is_empty() || node.is_empty() {
        return Err("broken element ref");
    }
    Ok(NodeRef { user_id, chat_id, session, window, tree_gen, node })
}

pub fn check_ref(node: &NodeRef, user_id: i64, chat_id: i64, session: u64, tree_gen: u64) -> Result<(), &'static str> {
    if node.user_id != user_id || node.chat_id != chat_id || node.session != session {
        return Err("that element belongs to another chat");
    }
    if node.tree_gen != tree_gen {
        return Err("the accessibility tree changed; inspect the window again");
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameRef {
    pub user_id: i64,
    pub chat_id: i64,
    pub session: u64,
    pub generation: u64,
    pub id: u64,
}

pub fn encode_frame(frame: &FrameRef) -> String {
    format!("f1|{}|{}|{}|{}|{}", frame.user_id, frame.chat_id, frame.session, frame.generation, frame.id)
}

pub fn decode_frame(text: &str) -> Result<FrameRef, &'static str> {
    let mut parts = text.split('|');
    if parts.next() != Some("f1") {
        return Err("not a frame id");
    }
    let user_id = parts.next().and_then(|p| p.parse().ok()).ok_or("broken frame id")?;
    let chat_id = parts.next().and_then(|p| p.parse().ok()).ok_or("broken frame id")?;
    let session = parts.next().and_then(|p| p.parse().ok()).ok_or("broken frame id")?;
    let generation = parts.next().and_then(|p| p.parse().ok()).ok_or("broken frame id")?;
    let id = parts.next().and_then(|p| p.parse().ok()).ok_or("broken frame id")?;
    if parts.next().is_some() {
        return Err("broken frame id");
    }
    Ok(FrameRef { user_id, chat_id, session, generation, id })
}

pub fn check_frame(frame: &FrameRef, user_id: i64, chat_id: i64, session: u64, generation: u64) -> Result<(), &'static str> {
    if frame.user_id != user_id || frame.chat_id != chat_id || frame.session != session {
        return Err("that frame belongs to another chat");
    }
    if frame.generation != generation {
        return Err("the screen changed since this frame; take another screenshot");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_chat_gets_its_own_stable_session() {
        let mut gate = Gate::closed();
        let a = gate.authorize(1, 7);
        assert_eq!(a, gate.authorize(1, 7));
        let b = gate.authorize(2, 8);
        assert_ne!(a, b);
        assert_ne!(a, gate.authorize(1, 8));
        gate.emergency_stop();
        assert!(gate.pressed.is_empty());
    }

    #[test]
    fn a_ref_from_another_chat_or_an_old_tree_is_refused() {
        let node = NodeRef { user_id: 1, chat_id: 4, session: 2, window: "0xabc".into(), tree_gen: 3, node: "submit".into() };
        let text = encode_ref(&node);
        assert_eq!(decode_ref(&text).unwrap(), node);
        assert!(check_ref(&node, 1, 4, 2, 3).is_ok());
        assert!(check_ref(&node, 9, 4, 2, 3).is_err());
        assert!(check_ref(&node, 1, 4, 2, 4).is_err());
        assert!(decode_ref("r1|1|4|2|0xabc|3").is_err());
    }

    #[test]
    fn a_frame_from_another_chat_or_a_moved_screen_is_refused() {
        let frame = FrameRef { user_id: 1, chat_id: 4, session: 2, generation: 5, id: 8 };
        assert!(check_frame(&decode_frame(&encode_frame(&frame)).unwrap(), 1, 4, 2, 5).is_ok());
        assert!(check_frame(&frame, 1, 5, 2, 5).is_err());
        assert!(check_frame(&frame, 1, 4, 2, 6).is_err());
    }
}