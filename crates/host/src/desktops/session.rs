//! Session tools the Hyprland backend calls. They are not a shell the model can reach.

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Input {
    state: Mutex<InputState>,
}

#[derive(Default)]
struct InputState {
    enabled: bool,
    pid: Option<u32>,
}

impl Input {
    pub fn enable(&self) {
        self.state.lock().unwrap().enabled = true;
    }

    pub fn interrupt(&self) {
        let mut state = self.state.lock().unwrap();
        state.enabled = false;
        if let Some(pid) = state.pid {
            // The child cannot be reaped while this lock is held. SIGTERM lets keys.c
            // release the actual held keys before destroying its virtual device.
            signal_child(pid);
        }
    }

    pub fn while_enabled<T>(&self, action: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        let state = self.state.lock().unwrap();
        if !state.enabled {
            return Err("desktop input was stopped".into());
        }
        action()
    }

    // Only input helpers with small replies run here. Tree dumps and PNGs use output().
    fn run(&self, cmd: &mut Command) -> Result<Output, String> {
        self.run_with(cmd, None)
    }

    fn run_with(&self, cmd: &mut Command, stdin_text: Option<&str>) -> Result<Output, String> {
        let mut child = {
            let mut state = self.state.lock().unwrap();
            if !state.enabled || state.pid.is_some() {
                return Err("desktop input is stopped or busy".into());
            }
            if stdin_text.is_some() {
                cmd.stdin(Stdio::piped());
            }
            let child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
            state.pid = Some(child.id());
            child
        };
        if let Some(text) = stdin_text {
            if let Some(mut stdin) = child.stdin.take() {
                use std::io::Write;
                let _ = stdin.write_all(text.as_bytes());
            }
        }
        let start = Instant::now();
        let mut interrupted = None;
        loop {
            let mut state = self.state.lock().unwrap();
            let status = child.try_wait();
            if matches!(status, Ok(Some(_))) {
                state.pid = None;
                if !state.enabled {
                    return Err("input was interrupted; delivery is uncertain".into());
                }
                drop(state);
                return child.wait_with_output().map_err(|e| e.to_string());
            }
            if !state.enabled {
                interrupted.get_or_insert_with(Instant::now);
            }
            let unresponsive = interrupted.is_some_and(|at| at.elapsed() >= Duration::from_millis(100));
            if status.is_err() || unresponsive || start.elapsed() >= Duration::from_secs(5) {
                state.pid = None;
                drop(state);
                let _ = child.kill();
                let _ = child.wait();
                return Err("input timed out or was interrupted; delivery is uncertain".into());
            }
            drop(state);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn signal_child(pid: u32) {
    // A reused pid belongs to some other process. Only the child we spawned has us as parent.
    if parent_of(pid) != Some(std::process::id()) {
        return;
    }
    unsafe { kill(pid as i32, 15) };
}

fn parent_of(pid: u32) -> Option<u32> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("PPid:") {
            return rest.trim().parse().ok();
        }
    }
    None
}

unsafe extern "C" {
    fn kill(pid: i32, signal: i32) -> i32;
}

pub fn helpers_dir() -> PathBuf {
    if let Ok(path) = std::env::var("TULPA_DESKTOP_CONTROL_HELPERS") {
        return PathBuf::from(path);
    }
    // A packaged host can ship helpers beside the executable. A library consumer
    // may have its target directory outside this workspace.
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|p| p.join("helpers"))) {
        if dir.join("atspi_tree.py").is_file() {
            return dir;
        }
    }
    // Tulpa builds in a staging directory and renames it before running
    // the plugin. The compiled manifest path then points at the old tree.
    if let Some(dir) = std::env::var_os("TULPA_PLUGIN_DIR") {
        return PathBuf::from(dir).join("crates/host/helpers");
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("helpers")
}

pub fn pointer(input: &Input, args: &[&str]) -> Result<(), String> {
    let bin = helpers_dir().join("pointer");
    if !bin.is_file() {
        return Err("the virtual pointer helper is not built".into());
    }
    let output = input.run(Command::new(bin).args(args))?;
    if output.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
}

pub fn keys(input: &Input, args: &[&str]) -> Result<(), String> {
    let bin = helpers_dir().join("keys");
    if !bin.is_file() {
        return Err("the key helper is not built, so a key cannot be held".into());
    }
    let status = input.run(Command::new(bin).args(args))?.status;
    if status.success() {
        return Ok(());
    }
    Err(format!("keys exited with {status}"))
}

pub fn type_text(input: &Input, text: &str) -> Result<(), String> {
    // `-` reads stdin, so the typed text is not an argument of the process.
    let output = input.run_with(Command::new("wtype").arg("-"), Some(text))?;
    if output.status.success() {
        return Ok(());
    }
    Err("wtype failed".into())
}

pub fn chord(input: &Input, chord: &str) -> Result<(), String> {
    let mut args: Vec<&str> = Vec::new();
    let parts: Vec<&str> = chord.split('+').collect();
    if parts.is_empty() {
        return Err("empty chord".into());
    }
    let (mods, key) = parts.split_at(parts.len() - 1);
    for modifier in mods {
        args.extend(["-M", *modifier]);
    }
    args.extend(["-k", key[0]]);
    for modifier in mods.iter().rev() {
        args.extend(["-m", *modifier]);
    }
    let output = input.run(Command::new("wtype").args(args))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!("wtype failed: {}", String::from_utf8_lossy(&output.stderr).trim()))
    }
}

pub fn atspi(input: &Input, args: &[String], stdin_text: Option<&str>) -> Result<serde_json::Value, String> {
    let script = helpers_dir().join("atspi_tree.py");
    if !script.is_file() {
        return Err("AT-SPI helper is missing".into());
    }
    let mut cmd = Command::new("python3");
    cmd.arg(script).args(args).env("GTK_MODULES", "");
    let dump = args.first().is_some_and(|op| op == "dump");
    let output = if dump {
        cmd.output().map_err(|e| format!("AT-SPI: {e}"))?
    } else {
        input.run_with(&mut cmd, stdin_text)?
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let value: serde_json::Value = serde_json::from_str(text.trim()).unwrap_or(serde_json::Value::Null);
    if let Some(error) = value.get("error").and_then(|e| e.as_str()) {
        return Err(error.to_string());
    }
    if !output.status.success() || value.is_null() || (!dump && value["ok"] != true) {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("AT-SPI returned nothing ({})", err.trim()));
    }
    Ok(value)
}

pub fn which(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()))
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_interrupts_the_registered_child_and_blocks_later_spawns() {
        let input = Input::default();
        input.enable();
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| input.run(Command::new("sleep").arg("4")));
            let start = Instant::now();
            while input.state.lock().unwrap().pid.is_none() {
                assert!(start.elapsed() < Duration::from_secs(1));
                std::thread::yield_now();
            }
            input.interrupt();
            assert!(worker.join().unwrap().is_err());
            assert!(start.elapsed() < Duration::from_secs(1));
            assert!(input.run(&mut Command::new("true")).is_err());
            input.enable();
            assert!(input.run(&mut Command::new("true")).unwrap().status.success());
        });
    }
}
