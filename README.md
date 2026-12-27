# tulpa-desktop-control

A [Tulpa](https://github.com/SAANN3/llm-tulpa) plugin that lets your agent use desktop apps on Hyprland. It can read controls by name, type into fields and click what it sees in a screenshot.

![A GTK packing list on the left and the corresponding plugin calls and results on the right](./readme/preview.gif)

A script calls the plugin over JSON-RPC to add a memory card and mark all three items as packed. The trace shows each tool, its target or value and a summary of the result. Control names stand in for opaque references. The demo uses a real GTK app and AT-SPI with simulated Hyprland window metadata.

[Installation](#installation) · [Access](#access) · [Screenshots](#screenshots) · [Drag and drop](#drag-and-drop) · [Docker](#docker) · [Development](./AGENTS.md)

## What you get

- **Native controls.** Inspect an app through AT-SPI and use the returned references to fill a field or press a button.
- **Visual control.** Take a screenshot of a window, monitor or region. A vision model can use that frame to point and click when an app exposes no controls.
- **OCR and Set-of-Mark.** Read text locally or click numbered controls and labels on a screenshot.
- **Mouse and keyboard.** Scroll, drag, send shortcuts, move the pointer in relative mode or hold a key for up to two seconds.
- **Desktop access.** Enabling the plugin gives every Tulpa user full desktop access. Switches in **Computer** can narrow your own account.

## Requirements

Tested on Linux with Hyprland 0.57. The plugin runs inside Tulpa. The Desktop Host connects to your graphical session under the same user ID. The Docker image includes the native dependencies. Both Hyprland setups require write access to `/dev/uinput` at startup.

| Feature | Requirements |
| --- | --- |
| Build and package | Rust, Cargo and Python 3.11+ |
| Window and pointer helpers | GCC, pkg-config, Wayland client headers, wayland-scanner and wayland-protocols with ext-foreign-toplevel-list-v1 |
| Screenshots | grim with `-T` for window capture, coreutils `timeout` and a vision model |
| Local text recognition | Optional Tesseract with English and Russian data on the Desktop Host. The Docker image includes both. |
| Native controls | Python with PyGObject and AT-SPI 2.0 |
| Text and shortcuts | wtype |
| Timed key presses | Permission to use `/dev/uinput` |

## Installation

Run commands from the repository root. Choose one setup.

- **[Standalone host](#standalone-host)** for your own client or GUI. Skip `package.py` and the Tulpa installation steps.
- **[Native Tulpa](#native-tulpa)** to build the host on your machine and package the plugin.
- **[Docker](#docker)** to build a separate host image and the same plugin package without editing Tulpa’s Compose files.

All three builds compile the native helpers. For local builds, check the build output for warnings and look for `window`, `pointer` and `keys` in `crates/host/helpers/`. Keep the helpers with the checkout. If you move them, set `TULPA_DESKTOP_CONTROL_HELPERS` to their directory.

### Standalone host

You can use the desktop driver without running Tulpa. The standalone binary accepts the same commands as the plugin's `host` subcommand.

```bash
cargo build --release --locked -p computer-host
./target/release/computer-host desktops
./target/release/computer-host run --desktop hyprland
```

The host runs in the foreground and answers every request from a client on the same user ID. Use `--desktop fake` to try it without accessing your screen.

For a separate Rust project, copy the entire `crates/host/` directory, including `helpers/` and `build.rs`. Add it as a path dependency with `computer-host = { path = "host" }` if the copy sits beside your application's Cargo.toml. The host crate has no Tulpa SDK dependency. Keep the project's MIT license with the copy.

A GUI can run the host as a child process and use `computer_host::client` with the path from `computer_host::default_socket()`. The async `serve` entry point also accepts an implementation of `platform::Platform` and installs process-wide signal handlers. Your application supplies the user and chat IDs and is responsible for authenticating its users.

### Native Tulpa

With an empty `socket` setting, enabling the plugin starts a child process in Tulpa's graphical session. Disabling the plugin stops that child. No systemd units are installed for native use.

Cargo fetches the Rust SDK from the Tulpa Git repository at the revision pinned in `crates/plugin/Cargo.toml`. A fresh build needs network access to GitHub and crates.io. The SDK and other dependencies can be cached in advance with `cargo fetch --locked`.

Run the installer from a checkout. It builds the executable, checks native dependencies and runs `package.py`. To package sources alone, run `python3 -B package.py`.

```bash
./install.sh native
```

Upload the generated `.tulpa` file in Tulpa's plugin settings, install it, leave `socket` empty and save. Enabling the plugin gives every Tulpa user full desktop access; disabling it shuts down its host.

### External host

Set `socket` to an absolute client socket path to use a host you started yourself. The plugin leaves that process running when disabled. You can try the tools without giving them access to your desktop by running the test driver.

```bash
./target/release/tulpa-desktop-control host run --desktop fake
```

Enter the expanded path to `$XDG_RUNTIME_DIR/tulpa-desktop-control/host.sock` in Tulpa. Enable the plugin and try asking in chat:

> Find the Inventory window, enter Check 123 in the code field and press Submit once.

Press Ctrl+C in the host terminal to exit. Clear the socket setting to resume automatic startup.

## Access

There are no access modes, grants or per-user bindings. Enabling the plugin gives every Tulpa user full desktop access for as long as it stays enabled. Disabling the plugin ends the session. Only use it with a trusted Tulpa account and trusted processes under the desktop UID: any chat can then drive the whole desktop.

**Emergency stop.** Disable the plugin in Tulpa's settings, or terminate the host process. Stop interrupts active helpers and releases held keys. An input event already delivered to an app cannot be undone.

### Computer tab

Open **Settings → Computer** to narrow your own account.

- **Desktop** confirms that access is open while the plugin is enabled.
- **Permissions** controls window listing and inspection, screenshots, pointer input and keyboard input independently for your account. Switches default to fully on and never widen access.

Update the host together with the plugin. For Docker rerun `./install.sh docker` from the matching checkout before enabling the updated plugin.

## Screenshots

The plugin sends JPEGs with a default longest side of 1280 pixels. Adjust `max_edge` and `quality` in plugin settings. Screenshots are not rate-limited, but they still consume model context.

Each screenshot has a short `frame_id`. Coordinates run from 0 to 1000 on each axis of that picture, including crops. The top left is (0, 0). The bottom right is (1000, 1000). The `cursor` field uses the same scale and is null when outside the picture or unavailable. When targets are available, `cursor.inside_marks` lists all numbered bounds containing the pointer, including an empty list for a miss. It uses the current image even when the ring is hidden. The host keeps geometry for up to eight distinct views of one stationary window. Capturing the same area replaces its previous ID. A monitor capture stands alone. To refresh a current view, pass its frame_id instead of a window or monitor. The crop is retained unless you supply a new region.

Screenshots include coordinate guides and a cyan cursor ring by default. Set `grid` or `show_cursor` to false to hide them. Annotations only affect the JPEG sent to the model. A standalone coordinate click with `screenshot: true` returns the usual batch result, including a fresh view after 200 ms. The orange ring marks the requested point and cyan marks the sampled cursor. Feedback after a click or drag inherits the original capture options. For the same region, `image_changed` compares the original PNGs before annotation. A timer or animation can change the image even if the action had no effect. A subsequent screenshot of the same region also reports this comparison. Repeating the same gesture on an identical image adds `unchanged_repeats` and a hint to reconsider the target. Repeated input remains available for intentional actions. Check `completed` and `error` if capture fails after delivery.

Use the ID for the exact view you measured. You can omit it when only one view is current. Clicks, keyboard input, scrolling, dragging and accessibility actions invalidate old frames. Movement alone allows a follow-up click. A wheel request uses the current cursor inside the focused window. An optional frame ID also restricts it to the captured region. Desktop drivers that cannot report pointer position reject scrolling.

When batching actions with `computer.actions`, request at most one screenshot. For a follow-up after input, target the window or monitor directly. The host rejects a batch that would reuse an expired frame ID before sending any input. A window that moves during execution can still interrupt the batch. Check `completed` and `error` before retrying.

A pointer click reports `sent` when the compositor accepts the input. Check the resulting screen or accessibility tree before repeating an action, especially a form submission. Prefer a control reference when available.

### Drag and drop

Capture the focused window with `computer.screenshot`. Light rectangular objects on a canvas receive numbered targets by default. Set `tiles: false` to omit them. The host groups dense light areas and estimates red or dark foreground ink without running OCR. Yellow numbers identify candidate targets. Check the image before using them. Touching objects can merge and small or dark objects can be missed.

Use `computer.drag` with `{"frame_id":"<id>","mark":5,"to_mark":2,"screenshot":true}` or `{"frame_id":"<id>","x":500,"y":300,"to_x":160,"to_y":240}`. Both ends use the same window image or crop. The host moves to the start, presses, moves in steps and releases on one pointer device. The optional follow-up screenshot marks the destination. Check the application state to confirm the drop.

For relative input, `computer.mouse` with a button and `dx,dy` drags from the cursor in pixels. With an explicit `frame_id`, `x,y` and button, those offsets use the frame's 0–1000 scale.

### OCR and Set-of-Mark

By default `computer.screenshot` returns up to 160 visible words with confidence scores and bounding boxes. Set `ocr: false` to skip Tesseract entirely. Set `marks: false` to omit numbered controls and text labels while keeping tile detection independent. For a plain image use `{"window":"<address>","ocr":false,"marks":false,"tiles":false,"grid":false,"show_cursor":false}`.

For example, take a marked screenshot of the focused window with `{"window":"<address>"}`. If the result shows Inventory as mark 4, call `computer.click` with `{"frame_id":"<returned ID>","mark":4,"screenshot":true}`. The host checks the frame and clicks the center of the marked area. Copy the ID from that specific image. Numbers may change between captures. A mark and an accessibility ref are separate ways to select a target.

Window captures use AT-SPI controls when permitted and available. OCR supplies additional labels, including text on canvases. Monitor captures use OCR and tile detection. Yellow outlines and numbers appear on the returned image. Up to 60 targets are listed. A text label may be static or repeated, so check the surrounding UI before acting. A crop can help with small labels and crowded toolbars. Icons without a label or accessible control still need coordinates.

OCR runs on the host CPU. It reads the image through a pipe and has a five-second process timeout. Without Tesseract, the screenshot still works and reports `ocr_error`. AT-SPI marks remain available. On a native installation check `tesseract --list-langs` for `eng` and `rus`. OCR uses the screenshot permission and can return visible text in chat history. Treat the results with the same care as the image itself.

## Docker

Run the installer from a checkout on the Linux desktop as the logged-in user. It needs Python 3.11+, a local Docker daemon, Docker Compose and a systemd user manager with the Hyprland environment. It builds a separate image, packages the plugin and enables a per-user socket listener.

```bash
./install.sh docker
```

Upload the generated `.tulpa` file to Tulpa, install, leave `socket` empty, save and enable. The backend container must run as your UID and see `$HOME/.local/share/tulpa-desktop-control` at the same path. Tulpa’s standard Linux Compose setup mounts `/home`. The plugin detects Docker via `/.dockerenv`. The listener starts the desktop container on connection. The listener alone holds no input device.

Disabling the plugin closes the lifetime connection and stops its container. Enabling it again starts a new host.

The desktop container runs without networking, elevated capabilities or the Docker socket. It can access Wayland, Hyprland, AT-SPI and `/dev/uinput` for its entire lifetime. Only run trusted programs under the desktop UID. Docker daemon access also permits administrative commands.

For manual operation use `./docker/desktop run`, paste the printed client path into the plugin’s `socket` field and stop that service with `./docker/desktop down`. Automatic and manual hosts share one client path. Stop one before starting the other.

Disable the plugin before removing activation. This removes the user units, socket and launcher. It keeps the image, the plugin and its settings.

```bash
./install.sh remove-docker
```

### Connection lifetime

A lost plugin connection ends the managed host. A missing heartbeat also ends it within about eight seconds. If startup fails before graphical login or a host crashes, the next tool request attempts a fresh connection. A failed action is never replayed. If the compositor changes its socket paths, ensure the user manager (Docker) or Tulpa process (native) has the new session environment. For Docker startup errors, check `journalctl --user -u 'tulpa-desktop-control@*'`.

## More

- [Tool usage instructions](./SKILL.md)
- [Development, testing and adding a desktop driver](./AGENTS.md)

## License

Copyright (c) 2026 Blinov Vasily

This project is licensed under the [MIT License](./LICENSE).

The [Tulpa SDK](https://github.com/SAANN3/llm-tulpa/tree/c1e090d47f2a5d62a69f3b597f882e2464af7619/plugin-sdk/rust) and the [Hyprland protocol definition](./crates/host/helpers/hyprland-toplevel-mapping-v1.xml) retain their own license notices.
