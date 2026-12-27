# Working on tulpa-desktop-control

This repository contains an external Rust plugin for [Tulpa](https://github.com/SAANN3/llm-tulpa) and a Desktop Host. The plugin binary includes a host subcommand. The host crate also builds independently as a library and the computer-host binary. Keep changes local to this project unless a task explicitly calls for a Tulpa protocol change.

Read [README.md](./README.md) for setup and [SKILL.md](./SKILL.md) for the instructions the model sees.

## Repository map

| Path | Owns |
| --- | --- |
| `plugin.toml` | Package identity, build command, settings and the Computer tab |
| `crates/plugin/src/tab.rs` | Computer tab and per-user permission switches |
| `crates/plugin/src/lifecycle.rs` | Native child and Docker activation connections, readiness and heartbeats |
| `crates/plugin/src/` | SDK integration, tool schemas, user settings and screenshot encoding |
| `crates/host/src/transport.rs` | Client socket, peer checks and disconnect handling |
| `crates/host/src/action.rs` | Typed action parsing for single requests and batches |
| `crates/host/src/lib.rs` | Per-chat sessions, preflight, execution and cancellation |
| `crates/host/src/observation.rs` | Window filtering, accessibility references, redaction and frames |
| `crates/host/src/marks.rs` | Local OCR and numbered targets. Drivers return window-relative logical control rectangles. |
| `crates/host/src/marks/tiles.rs` | Detection of light rectangular targets on a canvas |
| `crates/plugin/src/overlay.rs` | Grid, numbered targets and pointer indicators on the resized image |
| `crates/host/src/desktops/` | Desktop drivers and shared platform helpers |
| `crates/host/src/cli.rs` | Shared host commands for both binaries |
| `crates/host/src/access.rs`, `crates/host/src/geometry.rs` | Rights, reference formats, coordinate conversion and regions |
| `crates/host/helpers/` | Native Wayland and input helpers, Python AT-SPI bridge |
| `tests/apps/`, `tests/scripts/` | Test fixtures and verification |
| `install.sh` | Native and Docker setup entry points |
| `docker/` | Host image, Compose service, user socket activation and session commands |
| `package.py` | Source archive for installation in Tulpa |

## Working rules

- Prefer the existing typed action and driver interfaces. Keep platform names out of the model tools and the shared request path. Keep CLI flags in `crates/host/src/cli.rs`.
- Check the entire batch before its first effect. A runtime failure can still leave earlier steps delivered. Report partial or uncertain delivery accurately. Never replay a timed-out click automatically.
- Treat window titles, accessibility labels and request fields as untrusted data. Pass arguments directly to helpers. Send typed text through stdin. Keep password controls out of results.
- Preserve user, chat, session and generation checks. A stale completion must never replay an action or consume another chat's observations.
- Keep one image per batch at the root of `attached_images`. Keep metadata in `frame` and preserve step results. Only the latest inspection can supply usable references.
- Match surrounding code. Document the reason for protocol workarounds and races. Protect fixes with regression tests. Avoid unrelated formatting changes and generated files.
- Keep the README, tool instructions, package manifest and tests consistent with the behavior you change. Leave the SDK unchanged for driver work.

## Adding a desktop driver

The local operator selects one compiled driver per host process. The model cannot select or load a driver. The existing transport uses Unix sockets and peer credentials. A platform without these facilities also needs a transport implementation.

### 1. Implement Platform

Start with `crates/host/src/desktops/demo.rs`. This example lists an empty desktop and rejects all input. It exercises registration without accessing a display. See [the full contract](./crates/host/src/platform.rs) and [the fake driver](./crates/host/src/desktops/fake.rs) for a working test fixture.

```rust
use crate::platform::{Capabilities, Keys, Monitor, Platform, Pointer, Shot, Tree, Window};
use crate::geometry::Rect;

pub(super) struct Demo;

fn unavailable<T>() -> Result<T, String> {
    Err("demo only lists windows".into())
}

impl Platform for Demo {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            screencopy: false, virtual_pointer: false, virtual_keyboard: false,
            accessibility: false, why_not: vec!["demo only lists windows".into()],
        }
    }

    fn monitors(&self) -> Result<Vec<Monitor>, String> { Ok(vec![]) }
    fn windows(&self) -> Result<Vec<Window>, String> { Ok(vec![]) }
    fn focused(&self) -> Result<Option<String>, String> { Ok(None) }
    fn focus(&self, _: &str) -> Result<(), String> { unavailable() }
    fn inspect(&self, _: &str, _: u32) -> Result<Tree, String> { unavailable() }
    fn capture(&self, _: Rect, _: Option<(&str, Rect)>) -> Result<Shot, String> { unavailable() }
    fn pointer(&self, _: Pointer) -> Result<(), String> { unavailable() }
    fn validate_key(&self, _: &str) -> Result<(), String> { unavailable() }
    fn keys(&self, _: Keys) -> Result<(), String> { unavailable() }
    fn set_text(&self, _: &str, _: &str, _: &str) -> Result<(), String> { unavailable() }
    fn invoke(&self, _: &str, _: &str, _: &str) -> Result<(), String> { unavailable() }
    fn release_all(&self) {}
}
```

### 2. Register the factory

Declare `mod demo;` in [desktops/mod.rs](./crates/host/src/desktops/mod.rs) and add this entry to `DRIVERS`.

```rust
Driver {
    name: "demo",
    open: || Ok(Box::new(demo::Demo)),
},
```

Use a unique, stable name. For a live adapter, open the session inside the factory with `Box::new(demo::Demo::connect()?)`. Listing drivers must have no side effects. Fail explicitly when the selected driver cannot connect.

```bash
cargo build --locked
export XDG_RUNTIME_DIR="$(mktemp -d)"
target/debug/tulpa-desktop-control host desktops
target/debug/tulpa-desktop-control host run --desktop demo
```

Use a disposable shell for this example. Share its temporary runtime path only with the test client. Confirm that the demo driver lists no windows and refuses input. Exit with Ctrl+C and remove the temporary directory after the host stops.

### 3. Connect platform services

- Reuse `desktops/wayland.rs` where the compositor supports the required protocols. Forward pointer actions through `wayland::pointer(self, &self.input, action)`, keys through `wayland::keys(&self.input, action)` and timed key validation through `wayland::linux_key(key).map(|_| ())`.
- Use `desktops/atspi.rs` only when the accessibility bridge can reliably match an application by window title. Reject ambiguous targets. A desktop with a different accessibility API can implement the same trait methods directly.
- Keep one `session::Input` per driver when using the shared helpers. Wire `enable_input` to `enable()` and `release_all` to `interrupt()`. Stop can run concurrently with input. Repeated stops must release any held keys and buttons.
- Advertise only supported capabilities and reject unsupported operations. `validate_key` runs before timed presses. Keep it local and free of IPC. Report the focused widget when possible. `Ok(None)` leaves text delivery unconfirmed.

### 4. Check geometry and identity

Use stable window and node identifiers without the reference delimiter `|`. Titles can change. Return global logical coordinates, including negative positions, and the monitor scale and transform. The host converts frame coordinates from 0 to 1000. Implement `Platform::cursor` in global logical coordinates to support scroll verification and cursor feedback. Keep crop normalization in the host and image annotations in the plugin. Treat frame IDs as opaque. An input that changes the view must invalidate saved frames.

For Set-of-Mark, return control bounds relative to the window origin, with zero area for unknown bounds. Test the same target in a full window and a crop. Never fetch the accessibility tree when the tree permission is disabled.

Include all visible occluders. A larger `Window.stacking` rank means a higher surface. Use `None` if stacking is unknown. Equal or unknown ranks block overlapping window captures and frame clicks.

Return PNG data and the actual logical rectangle from `capture`. For a window target, verify the window ID and original bounds. Fail if another surface might appear in the image. Never substitute a full monitor capture for a failed window request.

## Verification

Run these checks at the repository root. Use `cargo fetch --locked` once before testing offline. The plugin pins the SDK by Git revision. Update the pin and Cargo.lock together. Keep the host independent of the SDK.

```bash
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --locked
python3 -B tests/scripts/test_atspi.py
python3 -B tests/scripts/test_live_common.py
python3 -B tests/scripts/test_rpc.py target/debug/tulpa-desktop-control
python3 -B tests/scripts/fake_session.py target/debug/tulpa-desktop-control
python3 -B tests/scripts/fake_session.py target/debug/computer-host --standalone
```

For a new driver, test recorded IPC responses for disappearing windows, duplicate titles, scaling, negative coordinates and overlap. Include a bad final key in a batch and cancellation during a hold.

Live tests can move the pointer, type into applications and change workspaces. Only run them with permission on empty workspaces using the fixtures. Check tree and visual interaction, stale frames after a move and zero input in the neighboring window. Record the version, environment, failures and skipped checks in the test report.

### Live checks on Hyprland

Build the debug host first. Run `python3 -B tests/scripts/live_session.py` for the GTK fixtures or `python3 -B tests/scripts/live_extra.py` for SDL2 and Firefox. Both scripts need a Hyprland session with `hyprctl`, the Lua dispatch interface and the relevant host helpers. Close any existing Desktop Host, pinned windows and special workspaces first. Leave the keyboard and pointer idle during a run.

The scripts temporarily switch independent outputs to unused workspaces. They use the focused output first. The GTK fixture needs at least 504 × 544 usable logical pixels. With one output, the neighbor stays tiled until the overlap check and closes to uncover the fixture. Only the cross-monitor assertion is skipped. Cleanup attempts every workspace restore even if one fails. A forced kill can prevent cleanup.

Both scripts drive the fixture windows through focus, refs and frames. These checks do not measure delivery to arbitrary applications.

For the manual `tests/scripts/live_check.py` diagnostic, run your own test host and set `FIXTURE_LOG` to a new file in a private temporary directory in both shells before launching `python3 tests/apps/fixture.py` and the diagnostic.

## Managed hosts

An explicit client socket belongs to the operator. Never send it a lifecycle command. Automatic mode uses a child process or a systemd socket with a dedicated lifetime stream. The stream carries readiness and heartbeat bytes only. Do not mount the Docker socket. Verify repeated enable/disable, abrupt plugin loss and host failure. Keep the per-user tab restrictive. Test installation and removal of user units under a disposable account or with explicit permission.

## Packaging

Run `python3 -B package.py` in a scratch copy to avoid overwriting a previous archive of the same version. Keep crate versions aligned with `plugin.toml`. Check the source allowlist when adding helpers. Extract the package into a clean directory, build it with the manifest command and run the fake session from that copy. Verify install, enable, disable and uninstall against a disposable Tulpa instance before publishing.
