//! Accessibility bridge for desktops whose windows can be matched by title.
use super::session;
use crate::platform::{Node, Platform, Tree};
use crate::geometry::Rect;
use serde_json::Value;

pub(super) fn inspect(
    platform: &dyn Platform,
    input: &session::Input,
    address: &str,
    depth: u32,
) -> Result<Tree, String> {
    let title = title(platform, address)?;
    let value = session::atspi(input, &["dump".into(), title, depth.to_string()], None)?;
    let nodes = value
        .get("nodes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(Tree {
        generation: 1,
        truncated: value
            .get("truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        nodes: nodes.iter().filter_map(parse_node).collect(),
    })
}

pub(super) fn set_text(
    platform: &dyn Platform,
    input: &session::Input,
    window: &str,
    node: &str,
    text: &str,
) -> Result<(), String> {
    let title = title(platform, window)?;
    session::atspi(
        input,
        &["set".into(), title, node.into(), "-".into()],
        Some(text),
    )
    .map(|_| ())
}

pub(super) fn invoke(
    platform: &dyn Platform,
    input: &session::Input,
    window: &str,
    node: &str,
    action: &str,
) -> Result<(), String> {
    let title = title(platform, window)?;
    session::atspi(
        input,
        &["press".into(), title, node.into(), action.into()],
        None,
    )
    .map(|_| ())
}

pub(super) fn focused_widget(
    platform: &dyn Platform,
    input: &session::Input,
) -> Result<Option<String>, String> {
    // The focused window address is not the text caret. AT-SPI names the control when the
    // application exports one. A canvas or a page with no tree is `Ok(None)`, so typing stays available.
    let Some(address) = platform.focused()? else {
        return Ok(None);
    };
    let title = match title(platform, &address) {
        Ok(title) => title,
        Err(_) => return Ok(None),
    };
    match session::atspi(input, &["focused".into(), title], None) {
            // Typing a space while a button has focus activates it, including Submit.
            Ok(value) if matches!(value["role"].as_str(), Some("push button" | "button" | "toggle button" | "radio button" | "check box")) => {
                Err("a button has focus; use ref and value on an editable field, or click the field on a fresh frame before typing".into())
            }
            Ok(value) => Ok(value.get("name").and_then(Value::as_str).filter(|name| !name.is_empty()).map(str::to_string)),
            Err(_) => Ok(None),
        }
}

fn title(platform: &dyn Platform, address: &str) -> Result<String, String> {
    let windows = platform.windows()?;
    windows
        .into_iter()
        .find(|window| window.address == address)
        .map(|window| window.title)
        .filter(|title| !title.is_empty())
        .ok_or_else(|| format!("no window {address}"))
}

fn parse_node(value: &Value) -> Option<Node> {
    let rect = value.get("rect").and_then(Value::as_array);
    Some(Node {
        id: value.get("id").and_then(Value::as_str)?.to_string(),
        role: value
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        name: value
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        actions: value
            .get("actions")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        editable: value
            .get("editable")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        rect: Rect {
            x: rect
                .and_then(|items| items.first())
                .and_then(Value::as_i64)
                .unwrap_or(0) as i32,
            y: rect
                .and_then(|items| items.get(1))
                .and_then(Value::as_i64)
                .unwrap_or(0) as i32,
            width: rect
                .and_then(|items| items.get(2))
                .and_then(Value::as_i64)
                .unwrap_or(0) as i32,
            height: rect
                .and_then(|items| items.get(3))
                .and_then(Value::as_i64)
                .unwrap_or(0) as i32,
        },
    })
}
