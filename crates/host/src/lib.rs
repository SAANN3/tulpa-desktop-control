//! Desktop Host: one client socket, one driver and shared action checks.
//!
//! The plugin is a client. The model never talks to this socket. Peer credentials must match
//! the user who started the host, which is the same user as every other process under that
//! account, so this is not a sandbox between those processes.

pub mod access;
mod action;
mod cli;
mod desktops;
pub mod geometry;
mod observation;
mod marks;
pub mod platform;
mod transport;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use access::{check_ref, Gate, NodeRef, Rights};
use geometry::{map_norm, FrameGeom, Rect};
use action::{Action, Command, Element, Point, Step};
use serde_json::{json, Value};

use platform::{DragPath, Keys, Platform, Pointer, Window};

#[derive(Clone)]
struct SavedFrame {
    analysis: action::Analysis,
    fingerprint: u64,
    geom: FrameGeom,
    id: String,
    owner: access::FrameRef,
    marks: Vec<(i32, i32)>,
    region: Option<geometry::Region>,
    window: Option<String>,
    /// The target window's rectangle when the picture was taken. A crop uses a smaller `geom.rect`.
    anchor: Option<Rect>,
    monitor: String,
    monitor_rect: Rect,
}

impl SavedFrame {
    fn target(&self) -> action::Target {
        match &self.window {
            Some(window) => action::Target::Window(window.clone()),
            None => action::Target::Monitor(self.monitor.clone()),
        }
    }

    fn drag_path(&self, start: action::Aim, end: action::Aim) -> Result<DragPath, String> {
        if self.window.is_none() {
            return Err("drag requires a screenshot of the focused window".into());
        }
        let pixel = |aim| -> Result<_, String> {
            let (x, y) = self.coordinates(aim)?;
            Ok(map_norm(&self.geom, x, y)?)
        };
        let path = DragPath { start: pixel(start)?, end: pixel(end)? };
        if path.start == path.end { return Err("drag endpoints coincide".into()); }
        Ok(path)
    }

    fn coordinates(&self, aim: action::Aim) -> Result<(i32, i32), String> {
        match aim {
            action::Aim::Coordinates(x, y) => Ok((x, y)),
            action::Aim::Mark(id) => self.marks.get(id.get() - 1).copied()
                .ok_or_else(|| "unknown mark on this frame".into()),
        }
    }
}

struct Hit {
    x: i32,
    y: i32,
    normalized: (i32, i32),
    window_region: Option<Rect>,
}

struct Gesture {
    session: u64,
    region: Rect,
    fingerprint: u64,
    start: (i32, i32),
    end: (i32, i32),
    button: String,
    repeats: u32,
}

#[derive(Default)]
struct Observations {
    last_gesture: Option<Gesture>,
    focus: Option<String>,
    tree_gen: u64,
    refs: HashMap<String, String>,
    frames: VecDeque<SavedFrame>,
    /// Name AT-SPI gave the caret, when it could. `None` is a canvas, not permission to skip a later check.
    widget: Option<String>,
}

const VERSION: u32 = 1;
const MAX_LINE: usize = 14 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Caller {
    user_id: i64,
    chat_id: i64,
    mask: Rights,
}

struct Desktop {
    platform: Box<dyn Platform>,
    gate: Mutex<Gate>,
    recent: Mutex<VecDeque<(i64, i64, String)>>,
    observed: Mutex<Observations>,
    serial: Mutex<u64>,
    held_since: Mutex<Option<Instant>>,
    // A disconnected socket can only interrupt its own worker, even if a newer
    // request has already acquired the command lock.
    active: Mutex<Option<Arc<AtomicBool>>>,
}

impl Desktop {
    fn new(platform: Box<dyn Platform>) -> Self {
        Self {
            platform,
            gate: Mutex::new(Gate::closed()),
            recent: Mutex::new(VecDeque::new()),
            observed: Mutex::new(Observations::default()),
            serial: Mutex::new(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as u64),
            held_since: Mutex::new(None),
            active: Mutex::new(None),
        }
    }

    fn cancel_request(&self, token: &Arc<AtomicBool>) {
        token.store(true, Ordering::Release);
        let active = self.active.lock().unwrap();
        if active.as_ref().is_some_and(|current| Arc::ptr_eq(current, token)) {
            self.platform.release_all();
        }
    }

    fn request_cancelled(&self) -> bool {
        self.active.lock().unwrap().as_ref().is_some_and(|token| token.load(Ordering::Acquire))
    }

    fn next_serial(&self) -> u64 {
        let mut serial = self.serial.lock().unwrap();
        *serial += 1;
        *serial
    }

    fn release_expired(&self) {
        let stuck = self.held_since.lock().unwrap().is_some_and(|start| start.elapsed() > Duration::from_secs(3));
        if stuck {
            self.stop(&mut self.gate.lock().unwrap());
        }
    }

    fn handle(&self, request: Value, token: Arc<AtomicBool>) -> Value {
        let id = request.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        match self.dispatch(&request, token) {
            Ok(result) => json!({"v": VERSION, "id": id, "ok": true, "result": result}),
            Err(message) => json!({"v": VERSION, "id": id, "ok": false, "error": message}),
        }
    }

    #[cfg(test)]
    fn client(&self, request: &Value) -> Result<Value, String> {
        self.dispatch(request, Arc::default())
    }

    fn dispatch(&self, request: &Value, token: Arc<AtomicBool>) -> Result<Value, String> {
        if request.get("v").and_then(Value::as_u64) != Some(VERSION as u64) {
            return Err("unsupported host protocol".into());
        }
        let id = request.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        if id.is_empty() || id.len() > 256 {
            return Err("invalid request id".into());
        }
        let op = request.get("op").and_then(Value::as_str).unwrap_or("");
        let user_id = request.get("user_id").and_then(Value::as_i64).filter(|id| *id > 0).ok_or("invalid user_id")?;
        let chat_id = request.get("chat_id").and_then(Value::as_i64).ok_or("missing chat_id")?;
        let mask = mask_of(request);
        let key = (user_id, chat_id, id);
        let mut recent = self.recent.try_lock().map_err(|_| "another desktop command is running")?;
        self.release_expired();
        if recent.contains(&key) {
            return Err("duplicate request; observe the desktop before retrying".into());
        }
        if recent.len() >= 64 {
            recent.pop_front();
        }
        recent.push_back(key);
        let args = request.get("args").cloned().unwrap_or(Value::Null);
        let command = Command::parse(op, args)?;
        let caller = Caller { user_id, chat_id, mask };
        {
            let mut active = self.active.lock().unwrap();
            if token.load(Ordering::Acquire) {
                return Err("the request was cancelled before execution".into());
            }
            self.platform.enable_input();
            *active = Some(token);
        }
        let result = self.run(caller, command);
        *self.active.lock().unwrap() = None;
        result
    }

    fn run(&self, caller: Caller, command: Command) -> Result<Value, String> {
        match command {
            Command::Single(mut action) => {
                self.check_action(&caller, &mut action)?;
                self.execute(caller, action)
            }
            Command::Observe(action) => {
                let (point, target_aim) = match &action {
                    Action::Click { point, .. } => (point, point.aim),
                    Action::Drag { point, end, .. } => (point, *end),
                    _ => return Err("expected a pointer action".into()),
                };
                let saved = self.saved_frame(caller, point.id.as_deref())?;
                let (nx, ny) = saved.coordinates(target_aim)?;
                let target = saved.target();
                let click = json!({"x":nx, "y":ny});
                let mut result = self.run(caller, Command::Batch(vec![
                    Step { action, pause_ms: 0 },
                    Step { action: Action::Screenshot { target, region: saved.region, analysis: saved.analysis }, pause_ms: 200 },
                ]))?;
                if result["frame"]["frame_id"].is_string() {
                    result["frame"]["last_click"] = click;
                }
                Ok(result)
            }
            Command::Batch(mut steps) => {
                let mut stale = false;
                for step in &mut steps {
                    self.check_action(&caller, &mut step.action)?;
                    if stale && step.action.requires_frame() {
                        return Err("earlier input invalidates the frame; take a new screenshot by window or monitor".into());
                    }
                    stale |= step.action.invalidates_frames();
                }
                self.op_actions(caller, steps)
            }
        }
    }

    // Check the whole request before producing any effect. Access itself is open
    // while the plugin is enabled; only the caller's own switches can narrow it.
    fn check_action(&self, caller: &Caller, action: &mut Action) -> Result<(), String> {
        let Caller { user_id, chat_id, mask } = caller;
        if !mask.allows(action.kind().1) {
            return Err("that kind of desktop access is turned off".into());
        }
        match action {
            Action::Keyboard(Keys::Tap { key, .. }) => { self.platform.validate_key(key)?; }
            Action::Invoke(element) | Action::Fill { element, .. }
                if element.node.user_id != *user_id || element.node.chat_id != *chat_id => {
                return Err("that element belongs to another chat".into());
            }
            Action::Screenshot { target: action::Target::Frame(id), .. } => {
                self.saved_frame(*caller, Some(id))?;
            }
            Action::Drag { point, end, .. } => {
                let saved = self.saved_frame(*caller, point.id.as_deref())?;
                saved.drag_path(point.aim, *end)?;
            }
            Action::Click { point, .. } | Action::Move(point) => {
                // Bind implicit coordinates before any step can replace the observation.
                let saved = self.saved_frame(*caller, point.id.as_deref())?;
                saved.coordinates(point.aim)?;
                point.id = Some(saved.id);
            }
            Action::Scroll { frame: Some(id), .. } => { self.saved_frame(*caller, Some(id))?; }
            _ => {}
        }
        Ok(())
    }

    fn execute(&self, caller: Caller, action: Action) -> Result<Value, String> {
        let Caller { user_id, chat_id, .. } = caller;
        let session = self.gate.lock().unwrap().authorize(user_id, chat_id);
        if self.request_cancelled() {
            return Err("the request was cancelled before execution".into());
        }
        let changes_view = action.invalidates_frames();
        let pointer_gesture = matches!(action, Action::Click { .. } | Action::Drag { .. });
        let result = self.perform(caller, session, action);
        // Even a failed input can have partially reached the application.
        if changes_view {
            let mut observed = self.observed.lock().unwrap();
            observed.frames.clear();
            if result.is_err() || !pointer_gesture {
                observed.last_gesture = None;
            }
        }
        result
    }

    fn record_gesture(&self, frame: &SavedFrame, button: String, start: (i32, i32), end: (i32, i32)) {
        let mut observed = self.observed.lock().unwrap();
        let mut gesture = Gesture {
            session: frame.owner.session, region: frame.geom.rect, fingerprint: frame.fingerprint,
            start, end, button, repeats: 1,
        };
        if let Some(last) = &observed.last_gesture {
            if last.session == gesture.session && last.region == gesture.region
                && last.fingerprint == gesture.fingerprint && last.start == start
                && last.end == end && last.button == gesture.button {
                gesture.repeats = last.repeats.saturating_add(1);
            }
        }
        observed.last_gesture = Some(gesture);
    }

    fn perform(&self, caller: Caller, session: u64, action: Action) -> Result<Value, String> {
        match action {
            Action::Windows => self.op_windows(),
            Action::Inspect { window, depth } => self.op_inspect(caller, session, &window, depth),
            Action::Screenshot { target, region, analysis } => {
                let (target, region) = match target {
                    action::Target::Frame(id) => {
                        let saved = self.saved_frame(caller, Some(&id))?;
                        self.ensure_frame(&saved)?;
                        (saved.target(), region.or(saved.region))
                    }
                    target => (target, region),
                };
                self.op_shot(caller, session, target, region, analysis)
            }
            Action::Focus(window) => self.op_focus(&window),
            Action::Invoke(element) => {
                let node = self.resolve_ref(&element, caller, session)?;
                self.platform.invoke(&node.window, &node.node, "press")?;
                Ok(json!({"delivery":"confirmed", "via":"accessibility", "ref":element.id}))
            }
            Action::Fill { element, value } => {
                let node = self.resolve_ref(&element, caller, session)?;
                self.platform.set_text(&node.window, &node.node, &value)?;
                Ok(json!({"delivery":"confirmed", "via":"accessibility"}))
            }
            Action::Click { point, button } => {
                let (hit, frame) = self.point(caller, &point)?;
                let Hit { x, y, normalized: (nx, ny), window_region } = hit;
                self.physical_click(&button, x, y, window_region)?;
                self.record_gesture(&frame, button, (nx, ny), (nx, ny));
                Ok(json!({"delivery":"sent", "via":"pointer", "x":nx, "y":ny, "note":"look again to confirm the result"}))
            }
            Action::Keyboard(keys) => self.op_keys(keys),
            Action::Drag { point, end, button } => {
                let saved = self.saved_frame(caller, point.id.as_deref())?;
                self.ensure_frame(&saved)?;
                let path = saved.drag_path(point.aim, end)?;
                let (x, y) = saved.coordinates(point.aim)?;
                let (to_x, to_y) = saved.coordinates(end)?;
                if saved.window.as_deref() != Some(&self.same_focus()?) {
                    return Err("focus the captured window before dragging".into());
                }
                self.gate.lock().unwrap().press(&button);
                let result = self.platform.pointer(Pointer::DragAbsolute {
                    name: button.clone(), path, region: saved.geom.rect,
                });
                self.gate.lock().unwrap().release(&button);
                result?;
                self.record_gesture(&saved, button, (x, y), (to_x, to_y));
                Ok(json!({"delivery":"sent","via":"pointer","x":x,"y":y,"to_x":to_x,"to_y":to_y}))
            }
            Action::Move(point) => {
                let (Hit { x, y, normalized: (nx, ny), .. }, _) = self.point(caller, &point)?;
                self.same_focus()?;
                self.platform.pointer(Pointer::MoveAbsolute { x, y })?;
                Ok(json!({"delivery":"sent", "via":"pointer", "x":nx, "y":ny}))
            }
            Action::Scroll { frame, dx, dy } => {
                let focus = self.same_focus()?;
                let window = uncovered(&self.platform.windows()?, &focus)?;
                let (x, y) = self.platform.cursor().ok_or("cannot verify scroll position")?;
                if !window.contains(x, y) {
                    return Err("move the pointer inside the focused window before scrolling".into());
                }
                if frame.is_some() {
                    let saved = self.saved_frame(caller, frame.as_deref())?;
                    self.ensure_frame(&saved)?;
                    if !saved.geom.rect.contains(x, y) {
                        return Err("the cursor is outside this frame".into());
                    }
                }
                self.same_focus()?;
                self.platform.pointer(Pointer::Scroll { dx, dy })?;
                Ok(json!({"delivery":"sent", "via":"pointer"}))
            }
            Action::Mouse(pointer) => {
                self.same_focus()?;
                self.platform.pointer(pointer)?;
                Ok(json!({"delivery":"sent", "via":"pointer"}))
            }
        }
    }

    /// The window must exist. The error does not repeat the window's title.
    fn allow_window(&self, address: &str) -> Result<(), String> {
        let windows = self.platform.windows()?;
        windows.iter().find(|window| window.address == address).ok_or_else(|| format!("no window {address}"))?;
        Ok(())
    }

    fn op_focus(&self, address: &str) -> Result<Value, String> {
        self.allow_window(address)?;
        self.platform.focus(address)?;
        let now = self.platform.focused()?;
        if now.as_deref() != Some(address) {
            return Err("focus was not confirmed".into());
        }
        self.observe_focus(now);
        Ok(json!({"window": address, "delivery": "confirmed"}))
    }

    fn physical_click(&self, button: &str, x: i32, y: i32, window_region: Option<Rect>) -> Result<(), String> {
        let name = if button == "right" { "right" } else { "left" };
        let times = if button == "double" { 2 } else { 1 };
        self.same_focus()?;
        self.gate.lock().unwrap().press(name);
        let result = self.platform.pointer(Pointer::Click { x, y, window_region, name: name.into(), times });
        self.gate.lock().unwrap().release(name);
        result
    }

    fn point(&self, caller: Caller, point: &Point) -> Result<(Hit, SavedFrame), String> {
        let saved = self.saved_frame(caller, point.id.as_deref())?;
        self.ensure_frame(&saved)?;
        let normalized = saved.coordinates(point.aim)?;
        let (x, y) = map_norm(&saved.geom, normalized.0, normalized.1).map_err(str::to_string)?;
        Ok((Hit { x, y, normalized, window_region: saved.window.as_ref().map(|_| saved.geom.rect) }, saved))
    }

    fn observe_focus(&self, focus: Option<String>) {
        let mut observed = self.observed.lock().unwrap();
        if observed.focus != focus {
            *observed = Observations { focus, ..Default::default() };
        }
    }

    fn ensure_frame(&self, saved: &SavedFrame) -> Result<(), String> {
        if let Some(address) = saved.window.as_deref() {
            let windows = self.platform.windows()?;
            let current = windows.iter().find(|item| item.address == address).ok_or("that window is gone; take another screenshot")?;
            if Some(current.rect) != saved.anchor {
                return Err("the window moved; take another screenshot".into());
            }
            uncovered(&windows, address)?;
        }
        let monitors = self.platform.monitors()?;
        let center_x = saved.geom.rect.x.saturating_add(saved.geom.rect.width / 2);
        let center_y = saved.geom.rect.y.saturating_add(saved.geom.rect.height / 2);
        let Some(monitor) = monitors.iter().find(|monitor| monitor.rect.contains(center_x, center_y)) else {
            return Err("the monitor changed; take another screenshot".into());
        };
        if monitor.name != saved.monitor || monitor.rect != saved.monitor_rect || monitor.scale != saved.geom.scale || monitor.transform != saved.geom.transform {
            return Err("the monitor changed; take another screenshot".into());
        }
        Ok(())
    }

    fn same_focus(&self) -> Result<String, String> {
        let expected = self.observed.lock().unwrap().focus.clone().ok_or("observe or focus the target window first")?;
        if self.platform.focused()?.as_deref() != Some(&expected) {
            self.observe_focus(None);
            return Err("focus changed since the last observation; look again before acting".into());
        }
        if self.request_cancelled() {
            return Err("the request was cancelled before input".into());
        }
        Ok(expected)
    }

    fn resolve_ref(&self, element: &Element, caller: Caller, session: u64) -> Result<NodeRef, String> {
        let Caller { user_id, chat_id, .. } = caller;
        let mut node = element.node.clone();
        let observed = self.observed.lock().unwrap();
        check_ref(&node, user_id, chat_id, session, observed.tree_gen).map_err(str::to_string)?;
        node.node = observed.refs.get(&element.id).ok_or("unknown ref; inspect the window again")?.clone();
        if observed.focus.as_deref() != Some(&node.window) {
            return Err("focus the target window and inspect it again".into());
        }
        drop(observed);
        self.same_focus()?;
        Ok(node)
    }

    fn op_keys(&self, keys: Keys) -> Result<Value, String> {
        self.same_focus()?;
        if let Keys::Text(text) = keys {
            let widget = self.platform.focused_widget()?;
            let previous = self.observed.lock().unwrap().widget.clone();
            if previous.is_some() && previous != widget {
                return Err("the focused control changed; inspect it again".into());
            }
            // Accessibility lookup can take long enough for the target to change.
            self.same_focus()?;
            self.platform.keys(Keys::Text(text))?;
            return Ok(json!({
                "delivery":"sent", "via":"keyboard", "widget":widget,
                "note":"check the target and text before continuing"
            }));
        }
        if let Keys::Tap { key, ms } = keys {
            *self.held_since.lock().unwrap() = Some(Instant::now());
            self.gate.lock().unwrap().press(&key);
            let result = self.platform.keys(Keys::Tap { key: key.clone(), ms });
            self.gate.lock().unwrap().release(&key);
            *self.held_since.lock().unwrap() = None;
            result?;
            return Ok(json!({"delivery":"sent", "via":"keyboard", "hold_ms":ms}));
        }
        self.platform.keys(keys)?;
        Ok(json!({"delivery":"sent", "via":"keyboard"}))
    }

    fn op_actions(&self, caller: Caller, steps: Vec<Step>) -> Result<Value, String> {
        let mut done = 0;
        let mut frame = None;
        let mut steps_out = Vec::new();
        let started = Instant::now();
        for step in steps {
            if self.request_cancelled() {
                return Ok(batch_stop(done, "the request was cancelled; delivery of earlier steps is uncertain", frame, steps_out));
            }
            let pause = step.pause_ms;
            if pause > 0 {
                let deadline = (Instant::now() + Duration::from_millis(pause)).min(started + Duration::from_secs(15));
                while Instant::now() < deadline {
                    if self.request_cancelled() {
                        return Ok(batch_stop(done, "the request was cancelled; delivery of earlier steps is uncertain", frame, steps_out));
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            if started.elapsed() >= Duration::from_secs(15) {
                return Ok(batch_stop(done, "the action list ran out of time", frame, steps_out));
            }
            let (op, _) = step.action.kind();
            match self.execute(caller, step.action) {
                Ok(value) => {
                    if op == "inspect" {
                        for earlier in &mut steps_out {
                            if earlier["op"] == "inspect" {
                                earlier["current"] = json!(false);
                                if let Some(nodes) = earlier["result"]["nodes"].as_array_mut() {
                                    for node in nodes {
                                        if let Some(object) = node.as_object_mut() {
                                            object.remove("ref");
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let public = if op == "screenshot" {
                        let metadata = json!({"frame_id": value["frame_id"]});
                        frame = Some(value);
                        metadata
                    } else {
                        value
                    };
                    let mut recorded = json!({"index": done, "op": op, "result": public});
                    if op == "inspect" {
                        recorded["current"] = json!(true);
                    }
                    steps_out.push(recorded);
                    done += 1;
                }
                Err(message) => {
                    return Ok(batch_stop(done, &message, frame, steps_out));
                }
            }
        }
        Ok(json!({"completed": done, "delivery": "sent", "frame": frame, "steps": steps_out}))
    }

    fn stop(&self, gate: &mut Gate) {
        gate.emergency_stop();
        self.platform.release_all();
        *self.held_since.lock().unwrap() = None;
        *self.observed.lock().unwrap() = Observations::default();
    }
}

pub use cli::host_cli;
pub use transport::{client, default_socket, runtime_dir, serve};
pub use desktops::{desktop_names, Fake, Hypr};

fn mask_of(request: &Value) -> Rights {
    match request.get("mask") {
        Some(mask) => serde_json::from_value(mask.clone()).unwrap_or_else(|_| Rights::none()),
        None => Rights::all(),
    }
}

fn uncovered(windows: &[Window], address: &str) -> Result<Rect, String> {
    let target = windows.iter().find(|window| window.address == address).ok_or_else(|| format!("no window {address}"))?;
    if !target.visible {
        return Err("that window is not visible".into());
    }
    for other in windows {
        if other.address == address || !other.visible || !other.rect.intersects(target.rect) {
            continue;
        }
        if !matches!((target.stacking, other.stacking), (Some(top), Some(bottom)) if top > bottom) {
            return Err("another window covers this one; focus it before capturing it".into());
        }
    }
    Ok(target.rect)
}

fn batch_stop(done: i32, error: &str, frame: Option<Value>, steps: Vec<Value>) -> Value {
    json!({"completed": done, "stopped_at": done, "error": error, "delivery": "partial", "frame": frame, "steps": steps})
}

fn is_secret(role: &str) -> bool {
    matches!(role.to_ascii_lowercase().as_str(), "password" | "password text")
}

pub fn run_blocking(name: Option<&str>) -> Result<(), String> {
    run_session(name, false)
}

fn run_session(name: Option<&str>, managed: bool) -> Result<(), String> {
    let platform = desktops::open(name)?;
    let client = default_socket();
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    runtime.block_on(transport::serve_session(&client, platform, managed)).map_err(|e| e.to_string())
}

pub fn run_fake_blocking() -> Result<(), String> {
    run_blocking(Some("fake"))
}

pub fn run_hypr_blocking() -> Result<(), String> {
    run_blocking(Some("hyprland"))
}

#[cfg(test)]
mod tests;
