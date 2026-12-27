//! The wire format is flat. Consume each field exactly once, then reject anything
//! left over. A single call and every step of a batch use this same parser.

use crate::access::{decode_ref, NodeRef, Right};
use crate::geometry::Region;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::platform::{Keys, Pointer};

pub(super) enum Target {
    Frame(String),
    Active,
    Monitor(String),
    Window(String),
}

pub(super) struct Point {
    pub id: Option<String>,
    pub aim: Aim,
}

#[derive(Clone, Copy)]
pub(super) enum Aim {
    Coordinates(i32, i32),
    Mark(std::num::NonZeroUsize),
}

#[derive(Clone, Copy)]
pub(super) struct Analysis {
    pub grid: bool,
    pub show_cursor: bool,
    pub ocr: bool,
    pub marks: bool,
    pub tiles: bool,
}

pub(super) struct Element {
    pub id: String,
    pub node: NodeRef,
}

pub(super) enum Action {
    Windows,
    Inspect { window: String, depth: u32 },
    Screenshot { target: Target, region: Option<Region>, analysis: Analysis },
    Focus(String),
    Invoke(Element),
    Click { point: Point, button: String },
    Fill { element: Element, value: String },
    Keyboard(Keys),
    Move(Point),
    Drag { point: Point, end: Aim, button: String },
    Scroll { frame: Option<String>, dx: i32, dy: i32 },
    Mouse(Pointer),
}

pub(super) struct Step {
    pub action: Action,
    pub pause_ms: u64,
}

pub(super) enum Command {
    Single(Action),
    Observe(Action),
    Batch(Vec<Step>),
}

impl Command {
    pub fn parse(op: &str, args: Value) -> Result<Self, String> {
        let mut fields = match args {
            Value::Null if matches!(op, "windows" | "screenshot") => Fields(Map::new()),
            other => Fields::new(other)?,
        };
        if op != "actions" {
            let feedback = matches!(op, "click" | "drag") && fields.optional("screenshot")?.unwrap_or(false);
            let action = Action::parse(op, fields)?;
            if feedback {
                if !matches!(action, Action::Click { .. } | Action::Drag { .. }) {
                    return Err("screenshot requires a pointer click or drag".into());
                }
                return Ok(Self::Observe(action));
            }
            return Ok(Self::Single(action));
        }
        let Some(Value::Array(raw)) = fields.0.remove("steps") else {
            return Err("steps must be a list".into());
        };
        fields.finish()?;
        if !(1..=16).contains(&raw.len()) {
            return Err("an action list needs 1 to 16 steps".into());
        }
        let mut steps = Vec::with_capacity(raw.len());
        let mut has_shot = false;
        let mut duration_ms = 0;
        for entry in raw {
            let mut fields = Fields::new(entry)?;
            let name = fields.name("op")?;
            if name == "windows" {
                return Err("windows is a standalone operation".into());
            }
            let pause_ms = fields.millis("pause_ms")?;
            let action = Action::parse(&name, fields)?;
            if matches!(action, Action::Screenshot { .. }) && std::mem::replace(&mut has_shot, true) {
                return Err("a list can contain only one screenshot".into());
            }
            duration_ms += pause_ms;
            if let Action::Keyboard(Keys::Tap { ms, .. }) = &action {
                duration_ms += ms;
            }
            if duration_ms > 15_000 {
                return Err("the pauses and holds exceed the 15 second batch budget".into());
            }
            steps.push(Step { action, pause_ms });
        }
        Ok(Self::Batch(steps))
    }
}

impl Action {
    pub fn requires_frame(&self) -> bool {
        matches!(self, Self::Move(_) | Self::Click { .. } | Self::Drag { .. }
            | Self::Scroll { frame: Some(_), .. } | Self::Screenshot { target: Target::Frame(_), .. })
    }

    pub fn invalidates_frames(&self) -> bool {
        matches!(self, Self::Drag { .. } | Self::Click { .. } | Self::Invoke(_) | Self::Fill { .. }
            | Self::Keyboard(_) | Self::Scroll { .. } | Self::Mouse(Pointer::Button { .. } | Pointer::Drag { .. }))
    }

    pub fn kind(&self) -> (&'static str, Right) {
        match self {
            Self::Windows => ("windows", Right::Tree),
            Self::Inspect { .. } => ("inspect", Right::Tree),
            Self::Screenshot { .. } => ("screenshot", Right::Shot),
            Self::Focus(_) => ("focus", Right::Mouse),
            Self::Invoke(_) | Self::Click { .. } => ("click", Right::Mouse),
            Self::Fill { .. } | Self::Keyboard(_) => ("keyboard", Right::Keyboard),
            Self::Drag { .. } => ("drag", Right::Mouse),
            Self::Move(_) | Self::Mouse(_) | Self::Scroll { .. } => ("mouse", Right::Mouse),
        }
    }

    fn parse(op: &str, mut f: Fields) -> Result<Self, String> {
        let action = match op {
            "windows" => Self::Windows,
            "focus" => Self::Focus(f.name("window")?),
            "inspect" => {
                let depth = f.optional::<u32>("depth")?.unwrap_or(4);
                if depth > 8 {
                    return Err("depth is limited to 8".into());
                }
                Self::Inspect { window: f.name("window")?, depth }
            }
            "screenshot" => {
                let target = if f.has("frame_id") {
                    Target::Frame(f.name("frame_id")?)
                } else if f.has("window") {
                    Target::Window(f.name("window")?)
                } else if f.has("monitor") {
                    Target::Monitor(f.name("monitor")?)
                } else {
                    Target::Active
                };
                let names = ["x", "y", "width", "height"];
                let region = match names.iter().filter(|name| f.has(name)).count() {
                    0 => None,
                    4 => Some(Region::new(f.take("x")?, f.take("y")?, f.take("width")?, f.take("height")?)?),
                    _ => return Err("a region needs x, y, width and height together".into()),
                };
                Self::Screenshot {
                    target, region,
                    analysis: Analysis {
                        grid: f.optional("grid")?.unwrap_or(true),
                        show_cursor: f.optional("show_cursor")?.unwrap_or(true),
                        ocr: f.optional("ocr")?.unwrap_or(true),
                        marks: f.optional("marks")?.unwrap_or(true),
                        tiles: f.optional("tiles")?.unwrap_or(true),
                    },
                }
            }
            "click" => {
                let button = f.optional::<String>("button")?.unwrap_or_else(|| "left".into());
                if f.has("ref") {
                    if button != "left" {
                        return Err("an accessible click requires the left button".into());
                    }
                    Self::Invoke(f.element()?)
                } else {
                    if !matches!(button.as_str(), "left" | "right" | "double") {
                        return Err("unknown mouse button".into());
                    }
                    let point = if f.has("mark") {
                        Point { id: Some(f.name("frame_id")?), aim: Aim::Mark(f.take("mark")?) }
                    } else { f.point()? };
                    Self::Click { point, button }
                }
            }
            "keyboard" if f.has("ref") => Self::Fill { element: f.element()?, value: f.text("value")? },
            "keyboard" if f.has("text") => Self::Keyboard(Keys::Text(f.text("text")?)),
            "keyboard" if f.has("chord") => {
                let chord = f.name("chord")?;
                if chord.split('+').any(|part| part.trim().is_empty()) {
                    return Err("chord contains an empty key".into());
                }
                Self::Keyboard(Keys::Chord(chord))
            }
            "keyboard" => Self::Keyboard(Keys::Tap { key: f.name("key")?, ms: f.millis("hold_ms")? }),
            "drag" => f.drag(false)?,
            "mouse" if f.has("x") && f.has("button") && f.has("dx") => f.drag(true)?,
            "mouse" if f.has("scroll_x") || f.has("scroll_y") => Self::Scroll {
                frame: f.optional("frame_id")?,
                dx: f.optional("scroll_x")?.unwrap_or(0),
                dy: f.optional("scroll_y")?.unwrap_or(0),
            },
            "mouse" if f.has("frame_id") && (f.has("dx") || f.has("down")) => {
                return Err("use drag with frame_id, x, y, to_x, to_y in one call; relative mouse movement takes dx and dy alone".into());
            }
            "mouse" if f.has("x") || f.has("y") || f.has("frame_id") => Self::Move(f.point()?),
            "mouse" => {
                let button = f.optional::<String>("button")?;
                if button.as_deref().is_some_and(|b| !matches!(b, "left" | "right" | "middle")) {
                    return Err("unknown mouse button".into());
                }
                Self::Mouse(match button {
                    Some(name) if f.has("down") => Pointer::Button { name, down: f.take("down")? },
                    Some(name) => Pointer::Drag { name, dx: f.take("dx")?, dy: f.take("dy")? },
                    None => Pointer::MoveRelative { dx: f.take("dx")?, dy: f.take("dy")? },
                })
            }
            _ => return Err("unknown desktop action".into()),
        };
        f.finish()?;
        Ok(action)
    }
}

struct Fields(Map<String, Value>);

impl Fields {
    fn new(value: Value) -> Result<Self, String> {
        match value {
            Value::Object(map) => Ok(Self(map)),
            _ => Err("arguments must be an object".into()),
        }
    }

    fn has(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    fn optional<T: DeserializeOwned>(&mut self, key: &str) -> Result<Option<T>, String> {
        self.0.remove(key).map(|value| {
            serde_json::from_value(value).map_err(|_| format!("invalid {key}"))
        }).transpose()
    }

    fn take<T: DeserializeOwned>(&mut self, key: &str) -> Result<T, String> {
        self.optional(key)?.ok_or_else(|| format!("{key} is required"))
    }

    fn name(&mut self, key: &str) -> Result<String, String> {
        let name: String = self.take(key)?;
        if name.trim().is_empty() || name.contains('\0') {
            return Err(format!("invalid {key}"));
        }
        Ok(name)
    }

    fn text(&mut self, key: &str) -> Result<String, String> {
        let value: String = self.take(key)?;
        if value.chars().count() > 500 {
            return Err(format!("{key} is limited to 500 characters"));
        }
        Ok(value)
    }

    fn millis(&mut self, key: &str) -> Result<u64, String> {
        let ms = self.optional(key)?.unwrap_or(0);
        if ms > 2000 {
            return Err(format!("{key} is limited to 2000"));
        }
        Ok(ms)
    }

    fn element(&mut self) -> Result<Element, String> {
        let id = self.name("ref")?;
        Ok(Element { node: decode_ref(&id)?, id })
    }

    fn drag(&mut self, offset: bool) -> Result<Action, String> {
        let button = self.optional::<String>("button")?.unwrap_or_else(|| "left".into());
        if !matches!(button.as_str(), "left" | "right" | "middle") {
            return Err("unknown drag button".into());
        }
        let id = Some(self.name("frame_id")?);
        let aim = if self.has("mark") {
            Aim::Mark(self.take("mark")?)
        } else {
            self.xy("x", "y")?
        };
        let end = if offset {
            let Aim::Coordinates(x, y) = aim else { return Err("offset requires x and y".into()) };
            let dx: i32 = self.take("dx")?;
            let dy: i32 = self.take("dy")?;
            Self::coordinates(x.saturating_add(dx), y.saturating_add(dy))?
        } else if self.has("to_mark") {
            Aim::Mark(self.take("to_mark")?)
        } else {
            self.xy("to_x", "to_y")?
        };
        Ok(Action::Drag { point: Point { id, aim }, end, button })
    }

    fn xy(&mut self, x: &str, y: &str) -> Result<Aim, String> {
        Self::coordinates(self.take(x)?, self.take(y)?)
    }

    fn point(&mut self) -> Result<Point, String> {
        let id = self.optional("frame_id")?;
        Ok(Point { id, aim: self.xy("x", "y")? })
    }

    fn coordinates(x: i32, y: i32) -> Result<Aim, String> {
        if !(0..=1000).contains(&x) || !(0..=1000).contains(&y) {
            return Err("coordinates must be integers from 0 to 1000".into());
        }
        Ok(Aim::Coordinates(x, y))
    }

    fn finish(self) -> Result<(), String> {
        if let Some(key) = self.0.keys().next() {
            return Err(format!("unexpected argument {key} for this action"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_batch_is_rejected_as_a_whole_before_it_starts() {
        let parse = |steps: Vec<Value>| Command::parse("actions", json!({"steps":steps}));
        assert!(parse(vec![]).is_err());
        let step = json!({"op":"keyboard", "text":"ok"});
        assert!(parse(vec![step.clone(); 16]).is_ok());
        assert!(parse(vec![step; 17]).is_err());
        assert!(parse(vec![json!({"op":"shell"})]).is_err());
        assert!(parse(vec![json!({"op":"actions","steps":[]})]).is_err());
    }
}
