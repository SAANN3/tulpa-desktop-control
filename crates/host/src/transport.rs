//! Unix socket transport and request lifetime. The client socket is the only way in.

use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Duration;
use serde_json::{json, Value};

use super::{Desktop, Platform, VERSION, MAX_LINE};

pub fn default_socket() -> PathBuf {
    runtime_dir().join("host.sock")
}

pub async fn serve(client: &Path, platform: Box<dyn Platform>) -> std::io::Result<()> {
    serve_session(client, platform, false).await
}

pub(super) async fn serve_session(
    client: &Path,
    platform: Box<dyn Platform>,
    managed: bool,
) -> std::io::Result<()> {
    prepare_dir(client.parent())?;
    let client_listener = bind_socket(client)?;
    let desktop = Arc::new(Desktop::new(platform));
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    // A managed host lives exactly as long as the plugin that attached it keeps pulsing.
    let owner = managed.then(watch_owner).transpose()?;
    let mut watchdog = tokio::time::interval(Duration::from_millis(200));
    loop {
        tokio::select! {
            _ = watchdog.tick() => {
                if let Some(owner) = &owner {
                    // A Docker attachment can disappear without forwarding EOF.
                    if owner.has_changed().is_err() || owner.borrow().elapsed() >= Duration::from_secs(8)
                        || !desktop.platform.session_alive() {
                        break;
                    }
                }
                desktop.release_expired();
            }
            _ = term.recv() => break,
            _ = interrupt.recv() => break,
            accepted = client_listener.accept() => spawn_client(accepted?.0, desktop.clone()),
        }
    }
    desktop.stop(&mut desktop.gate.lock().unwrap());
    if let Err(error) = std::fs::remove_file(client) {
        if error.kind() != std::io::ErrorKind::NotFound { return Err(error); }
    }
    Ok(())
}

// The lifetime pipe carries no commands. It is separate from the per-request
// client socket.
fn watch_owner() -> std::io::Result<tokio::sync::watch::Receiver<std::time::Instant>> {
    use std::io::{Read, Write};
    let (tx, rx) = tokio::sync::watch::channel(std::time::Instant::now());
    std::thread::Builder::new().name("host-owner".into()).spawn(move || {
        let mut input = std::io::stdin().lock();
        let mut byte = [0];
        while input.read_exact(&mut byte).is_ok() && byte == [1] {
            if tx.send(std::time::Instant::now()).is_err() {
                break;
            }
        }
    })?;
    std::io::stdout().write_all(b"READY\n")?;
    std::io::stdout().flush()?;
    Ok(rx)
}

fn spawn_client(stream: UnixStream, desktop: Arc<Desktop>) {
    if !peer_is_us(&stream) {
        return;
    }
    tokio::spawn(async move {
        let _ = answer(stream, desktop).await;
    });
}

fn peer_is_us(stream: &UnixStream) -> bool {
    stream.peer_cred().map(|cred| cred.uid() == libc_uid()).unwrap_or(false)
}

fn libc_uid() -> u32 {
    unsafe extern "C" {
        fn getuid() -> u32;
    }
    unsafe { getuid() }
}

async fn answer(stream: UnixStream, desktop: Arc<Desktop>) -> std::io::Result<()> {
    let peer = stream.as_raw_fd();
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read);
    let mut buf = Vec::new();
    let read_result = tokio::time::timeout(Duration::from_secs(5), (&mut lines).take(MAX_LINE as u64 + 1).read_until(b'\n', &mut buf)).await;
    let n = match read_result {
        Ok(Ok(n)) => n,
        _ => return Ok(()),
    };
    if n == 0 || buf.len() > MAX_LINE || !buf.ends_with(b"\n") {
        return Ok(());
    }
    let request: Value = serde_json::from_slice(buf.trim_ascii_end()).unwrap_or(Value::Null);
    let response = if request.is_null() {
        json!({"v": VERSION, "ok": false, "error": "the request was not JSON"})
    } else {
        finish_request(desktop, request, &mut lines, peer).await
    };
    let mut line = serde_json::to_vec(&response).unwrap_or_else(|_| b"{\"ok\":false}".to_vec());
    // The host carries the original PNG as base64 until the plugin shrinks it for Tulpa.
    if line.len() > MAX_LINE {
        line = serde_json::to_vec(&json!({"v": VERSION, "ok": false, "error": "the capture is too large"})).unwrap();
    }
    line.push(b'\n');
    let _ = tokio::time::timeout(Duration::from_secs(5), write.write_all(&line)).await;
    Ok(())
}

async fn finish_request(
    desktop: Arc<Desktop>,
    request: Value,
    lines: &mut BufReader<tokio::net::unix::OwnedReadHalf>,
    peer: std::os::fd::RawFd,
) -> Value {
    let token = Arc::new(AtomicBool::new(false));
    let worker_token = token.clone();
    let worker = desktop.clone();
    let work = tokio::task::spawn_blocking(move || worker.handle(request, worker_token));
    tokio::pin!(work);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(18);
    let mut saw_eof = false;
    let mut byte = [0u8; 1];
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return abandon(&desktop, &token, &mut work, "the desktop host timed out; delivery is uncertain and the action was not retried").await;
        }
        tokio::select! {
            biased;
            finished = &mut work => {
                return match finished {
                    Ok(value) => value,
                    Err(_) => json!({"v": VERSION, "ok": false, "error": "the desktop host stopped while handling the request; delivery is uncertain"}),
                };
            }
            read = lines.read(&mut byte), if !saw_eof => {
                match read {
                    Ok(0) => {
                        saw_eof = true;
                        // A client that only finished its write still wants the reply. A hung-up socket does not.
                        if write_hung_up(peer) {
                            return abandon(&desktop, &token, &mut work, "the client closed the connection; delivery of earlier steps is uncertain").await;
                        }
                    }
                    Ok(_) => {}
                    Err(_) => {
                        return abandon(&desktop, &token, &mut work, "the client connection failed; delivery is uncertain").await;
                    }
                }
            }
            // After SHUT_WR, read() keeps reporting EOF. Keep watching for a
            // subsequent full close without spinning on the always-readable fd.
            _ = tokio::time::sleep(Duration::from_millis(5)), if saw_eof => {
                if write_hung_up(peer) {
                    return abandon(&desktop, &token, &mut work, "the client disconnected; delivery is uncertain").await;
                }
            }
            _ = tokio::time::sleep(remaining) => {
                return abandon(&desktop, &token, &mut work, "the desktop host timed out; delivery is uncertain and the action was not retried").await;
            }
        }
    }
}

async fn abandon(
    desktop: &Desktop,
    token: &Arc<AtomicBool>,
    work: &mut std::pin::Pin<&mut tokio::task::JoinHandle<Value>>,
    error: &str,
) -> Value {
    desktop.cancel_request(token);
    if let Ok(Ok(value)) = tokio::time::timeout(Duration::from_millis(300), work).await {
        return value;
    }
    json!({"v": VERSION, "ok": false, "error": error})
}

fn write_hung_up(fd: std::os::fd::RawFd) -> bool {
    unsafe {
        let mut item = PollFd { fd, events: 0x0010, revents: 0 };
        poll(&mut item, 1, 0);
        item.revents & (0x0010 | 0x0008) != 0
    }
}

#[repr(C)]
struct PollFd {
    fd: std::os::fd::RawFd,
    events: i32,
    revents: i32,
}

unsafe extern "C" {
    fn poll(fds: *mut PollFd, nfds: std::ffi::c_int, timeout: std::ffi::c_int) -> std::ffi::c_int;
}

pub fn runtime_dir() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("tulpa-desktop-control")
}

pub async fn client(path: &Path, request: Value, timeout: Duration) -> Result<Value, String> {
    let mut stream = tokio::time::timeout(timeout, UnixStream::connect(path)).await.map_err(|_| "the desktop host did not answer".to_string())?.map_err(|e| format!("cannot connect to the desktop host: {e}"))?;
    let mut line = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
    line.push(b'\n');
    stream.write_all(&line).await.map_err(|e| e.to_string())?;
    let mut incoming = BufReader::new(stream).take(MAX_LINE as u64 + 1);
    let mut buf = Vec::new();
    tokio::time::timeout(timeout, incoming.read_until(b'\n', &mut buf)).await.map_err(|_| "the desktop host timed out".to_string())?.map_err(|e| e.to_string())?;
    serde_json::from_slice(&buf).map_err(|_| "the desktop host returned something other than JSON".to_string())
}

pub(super) fn prepare_dir(dir: Option<&Path>) -> std::io::Result<()> {
    let Some(dir) = dir else { return Ok(()) };
    if dir.symlink_metadata().is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(std::io::Error::other("refusing a symlinked socket directory"));
    }
    if dir.exists() {
        let meta = dir.metadata()?;
        if meta.uid() != libc_uid() {
            return Err(std::io::Error::other("socket directory is owned by another user"));
        }
    } else {
        std::fs::create_dir_all(dir)?;
    }
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

fn bind_socket(path: &Path) -> std::io::Result<UnixListener> {
    if path.symlink_metadata().is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(std::io::Error::other("refusing to replace a symlinked socket"));
    }
    if path.exists() {
        if std::os::unix::net::UnixStream::connect(path).is_ok() {
            return Err(std::io::Error::other("a desktop host is already listening here"));
        }
        let meta = path.symlink_metadata()?;
        if !meta.file_type().is_socket() || meta.uid() != libc_uid() {
            return Err(std::io::Error::other("refusing to replace a file that is not our stale socket"));
        }
        std::fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path)?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}