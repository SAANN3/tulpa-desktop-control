//! Observations are filtered and issued by the host, regardless of desktop.
use std::collections::HashMap;

use crate::access::{check_frame, encode_ref, FrameRef, NodeRef};
use crate::geometry::{FrameGeom, Region};
use serde_json::{json, Value};

use crate::action::{Analysis, Target};
use crate::marks;
use crate::platform::windows_json;
use crate::{is_secret, uncovered, Caller, Desktop, SavedFrame};

impl Desktop {
    pub(super) fn op_windows(&self) -> Result<Value, String> {
        let caps = self.platform.capabilities();
        let monitors = self.platform.monitors()?;
        let windows: Vec<_> = self.platform.windows()?.into_iter().filter(|window| window.visible).collect();
        let focused = self.platform.focused()?;
        let shown = focused.filter(|address| windows.iter().any(|window| window.address == *address));
        self.observe_focus(shown.clone());
        Ok(windows_json(&caps, &monitors, &windows, shown.as_deref()))
    }

    pub(super) fn op_inspect(&self, caller: Caller, session: u64, address: &str, depth: u32) -> Result<Value, String> {
        let Caller { user_id, chat_id, .. } = caller;
        self.allow_window(address)?;
        let tree = self.platform.inspect(address, depth)?;
        self.allow_window(address)?;
        let current = self.platform.focused()?;
        let active = current.as_deref() == Some(address);
        self.observe_focus(current.filter(|active| active == address));
        let tree_generation = self.next_serial();
        let mut refs = HashMap::new();
        let nodes = tree.nodes.iter().enumerate().filter(|(_, node)| !is_secret(&node.role)).map(|(index, node)| {
            let node_ref = encode_ref(&NodeRef {
                user_id,
                chat_id,
                session,
                window: address.into(),
                tree_gen: tree_generation,
                node: index.to_string(),
            });
            refs.insert(node_ref.clone(), node.id.clone());
            json!({
                "ref": node_ref,
                "role": node.role,
                "name": node.name,
                "actions": node.actions,
                "editable": node.editable,
            })
        }).collect::<Vec<_>>();
        let widget = if active { self.platform.focused_widget().ok().flatten() } else { None };
        let mut observed = self.observed.lock().unwrap();
        observed.tree_gen = tree_generation;
        observed.refs = refs;
        observed.widget = widget;
        Ok(json!({"window": address, "truncated": tree.truncated, "nodes": nodes}))
    }

    pub(super) fn saved_frame(&self, caller: Caller, id: Option<&str>) -> Result<SavedFrame, String> {
        let session = self.gate.lock().unwrap().authorize(caller.user_id, caller.chat_id);
        let observed = self.observed.lock().unwrap();
        let saved = match id {
            Some(id) => observed.frames.iter().find(|f| f.id == id),
            None if observed.frames.len() > 1 => return Err("multiple frames available; specify frame_id".into()),
            None => observed.frames.back(),
        }.ok_or("unknown frame; take another screenshot")?;
        check_frame(&saved.owner, caller.user_id, caller.chat_id, session, saved.geom.generation)?;
        Ok(saved.clone())
    }

    pub(super) fn op_shot(&self, caller: Caller, session: u64, target: Target, region: Option<Region>, analysis: Analysis) -> Result<Value, String> {
        let Caller { user_id, chat_id, .. } = caller;
        let monitors = self.platform.monitors()?;
        let (rect, window) = match target {
            Target::Window(address) => {
                self.allow_window(&address)?;
                (uncovered(&self.platform.windows()?, &address)?, Some(address))
            }
            Target::Monitor(name) => {
                let monitor = monitors.iter().find(|m| m.name == name).ok_or("unknown monitor")?;
                (monitor.rect, None)
            }
            Target::Frame(_) => return Err("unresolved frame".into()),
            Target::Active => {
                let monitor = monitors.iter().find(|m| m.focused).or_else(|| monitors.first()).ok_or("no monitor")?;
                (monitor.rect, None)
            }
        };
        let anchor = window.as_ref().map(|_| rect);
        let rect = match region {
            Some(region) => region.map(rect)?,
            None => rect,
        };
        let center_x = rect.x.saturating_add(rect.width / 2);
        let center_y = rect.y.saturating_add(rect.height / 2);
        let monitor = monitors.iter().find(|item| item.rect.contains(center_x, center_y)).ok_or("the capture is not on a known monitor")?;
        let monitor_name = monitor.name.clone();
        let monitor_rect = monitor.rect;
        let focused = self.platform.focused()?;
        if self.request_cancelled() {
            return Err("the request was cancelled before capture".into());
        }
        let shot = self.platform.capture(rect, window.as_deref().zip(anchor))?;
        let mut metadata = json!({});
        if analysis.grid { metadata["grid"] = json!(true); }
        if analysis.show_cursor { metadata["show_cursor"] = json!(true); }
        // Compare captures before drawing guides. Never retain the image in frame history.
        use std::hash::{DefaultHasher, Hasher};
        let mut hash = DefaultHasher::new();
        hash.write(&shot.png);
        let fingerprint = hash.finish();
        let mut crop = shot.rect;
        if let Some(bounds) = anchor {
            crop.x -= bounds.x;
            crop.y -= bounds.y;
        }
        let cursor = self.platform.cursor().and_then(|(x, y)| shot.rect.normalized(x, y));
        metadata["cursor"] = json!(cursor.map(|(x, y)| json!({"x":x, "y":y})));
        let targets = marks::analyze(&shot, crop, analysis, &mut metadata, cursor, || {
            if !caller.mask.tree || self.request_cancelled() { return None; }
            // Canvas applications may have no accessibility tree. Keep OCR targets usable.
            window.as_deref().and_then(|address| self.platform.inspect(address, 6).ok())
        });
        if self.request_cancelled() { return Err("cancelled during screenshot capture".into()); }
        if self.platform.focused()? != focused {
            return Err("focus changed during capture; take another screenshot".into());
        }
        if let Some(address) = window.as_deref() {
            self.allow_window(address)?;
            let windows = self.platform.windows()?;
            if windows.iter().find(|item| item.address == address).map(|item| item.rect) != anchor {
                return Err("the window moved during capture; take another screenshot".into());
            }
            uncovered(&windows, address)?;
        }
        let generation = self.next_serial();
        let owner = FrameRef { user_id, chat_id, session, generation, id: generation };
        let frame = base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, generation.to_be_bytes());
        let focus = focused.filter(|active| window.as_ref().is_none_or(|address| active == address));
        let focus = focus.filter(|address| self.allow_window(address).is_ok());
        self.observe_focus(focus);
        let scale = monitor.scale;
        let transform = monitor.transform;
        let geom = FrameGeom { rect: shot.rect, scale, transform, generation };

        let mut observed = self.observed.lock().unwrap();
        if let Some(last) = &observed.last_gesture {
            if last.session == session && last.region == geom.rect {
                let changed = last.fingerprint != fingerprint;
                metadata["image_changed"] = json!(changed);
                if !changed && last.repeats > 1 {
                    metadata["unchanged_repeats"] = json!(last.repeats);
                    metadata["hint"] = json!("Same gesture and unchanged image. Check the target before repeating.");
                }
            }
        }
        // Keep different crops of the same stable window. A repeated capture
        // replaces its predecessor. Monitor captures always stand alone.
        observed.frames.retain(|f| window.is_some() && f.window == window && f.anchor == anchor
            && f.owner.session == session && f.geom.rect != geom.rect && f.monitor_rect == monitor_rect
            && f.monitor == monitor_name && f.geom.scale == scale && f.geom.transform == transform);
        if observed.frames.len() >= 8 { observed.frames.pop_front(); }
        observed.frames.push_back(SavedFrame {
            geom, owner, analysis, fingerprint, marks: targets, region, id: frame.clone(), window, anchor, monitor: monitor_name, monitor_rect,
        });
        drop(observed);
        metadata["frame_id"] = json!(frame);

        metadata["width"] = json!(shot.rect.width);
        metadata["height"] = json!(shot.rect.height);
        metadata["coordinates"] = json!("integers 0 to 1000 on each axis of this frame");
        metadata["png_base64"] = Value::String(base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &shot.png));
        Ok(metadata)
    }
}
