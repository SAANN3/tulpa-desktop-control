//! An explicit socket belongs to the operator. Automatic hosts instead share
//! a lifetime connection with this plugin, separate from individual tool calls.
use std::{io, path::PathBuf, process::Stdio, time::Duration};

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::UnixStream,
    process::Command,
    sync::oneshot,
    task::JoinHandle,
    time::{interval, timeout},
};
use tulpa_plugin::Failure;

fn docker_root() -> io::Result<Option<PathBuf>> {
    if !std::path::Path::new("/.dockerenv").exists() {
        return Ok(None);
    }
    let home = std::env::var_os("HOME").ok_or_else(|| io::Error::other("HOME is unset"))?;
    Ok(Some(PathBuf::from(home).join(".local/share/tulpa-desktop-control")))
}

#[derive(Default)]
pub(super) struct Lifecycle {
    external: Option<PathBuf>,
    session: Option<Session>,
    enabled: bool,
}

struct Session {
    socket: PathBuf,
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl Lifecycle {
    pub async fn configure(&mut self, socket: Option<PathBuf>) -> Result<(), Failure> {
        self.disable().await;
        self.external = socket;
        Ok(())
    }

    /// Access itself is not per user: while the plugin is enabled every Tulpa
    /// user may act. Only the per-user permission switches can narrow it.
    pub fn allows(&self) -> bool {
        self.enabled
    }

    pub async fn enable(&mut self) -> Result<(), Failure> {
        if self.enabled { return Ok(()); }
        self.enabled = true;
        // The backend can start before graphical login. Keep the plugin loaded
        // and retry on demand, without polling or replaying a tool call.
        if let Err(error) = self.socket().await {
            eprintln!("Desktop unavailable on enable, will retry on demand: {error:?}");
        }
        Ok(())
    }

    pub async fn disable(&mut self) {
        self.enabled = false;
        if let Some(session) = self.session.take() {
            session.close().await;
        }
    }

    pub async fn connect(&mut self) -> Result<PathBuf, Failure> {
        self.socket().await
    }

    async fn socket(&mut self) -> Result<PathBuf, Failure> {
        if !self.enabled {
            return Err(Failure::from("desktop plugin is disabled".to_string()));
        }
        if let Some(path) = &self.external {
            return Ok(path.clone());
        }
        if let Some(session) = &self.session {
            if !session.task.is_finished() && session.socket.exists() {
                return Ok(session.socket.clone());
            }
        }
        // Reconnect only before dispatch. Retrying a failed action can deliver it twice.
        if let Some(previous) = self.session.take() {
            previous.close().await;
        }
        let session = timeout(Duration::from_secs(12), Session::start()).await
            .map_err(|_| Failure::from("desktop host startup timed out".to_string()))?
            .map_err(|error| Failure::from(format!("cannot start desktop host: {error}")))?;
        let socket = session.socket.clone();
        self.session = Some(session);
        Ok(socket)
    }
}

impl Session {
    async fn start() -> io::Result<Self> {
        let (stop, stopped) = oneshot::channel();
        if let Some(dir) = docker_root()? {
            let stream = UnixStream::connect(dir.join("activate.sock")).await
                .map_err(|e| io::Error::other(format!("check ./install.sh docker and the shared home directory ({e})")))?;
            let (mut reader, writer) = stream.into_split();
            ready(&mut reader).await?;
            let task = tokio::spawn(keep_alive(reader, writer, stopped));
            Ok(Self { socket: dir.join("client/host.sock"), stop, task })
        } else {
            let socket = computer_host::default_socket();
            let mut child = Command::new(std::env::current_exe()?)
                .args(["host", "managed"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .kill_on_drop(true)
                .spawn()?;
            let mut reader = child.stdout.take().unwrap();
            let writer = child.stdin.take().unwrap();
            ready(&mut reader).await?;
            let task = tokio::spawn(async move {
                keep_alive(reader, writer, stopped).await;
                let _ = child.wait().await;
            });
            Ok(Self { socket, stop, task })
        }
    }

    async fn close(mut self) {
        let _ = self.stop.send(());
        if timeout(Duration::from_secs(4), &mut self.task).await.is_err() {
            self.task.abort();
        }
    }
}

async fn ready(reader: &mut (impl AsyncRead + Unpin)) -> io::Result<()> {
    let mut line = [0; 6];
    reader.read_exact(&mut line).await
        .map_err(|_| io::Error::other("host exited before startup. Check session access, uinput and host logs"))?;
    if &line != b"READY\n" {
        return Err(io::Error::other("unexpected desktop startup response"));
    }
    Ok(())
}

async fn keep_alive(
    mut reader: impl AsyncRead + Unpin,
    mut writer: impl AsyncWrite + Unpin,
    mut stopped: oneshot::Receiver<()>,
) {
    let mut pulse = interval(Duration::from_secs(2));
    loop {
        tokio::select! {
            _ = &mut stopped => {
                let _ = writer.shutdown().await;
                drop(writer);
                // Wait for cleanup so the next enable can bind the same paths.
                let _ = reader.read_u8().await;
                break;
            }
            _ = reader.read_u8() => break,
            _ = pulse.tick() => {
                if writer.write_all(&[1]).await.is_err() {
                    break;
                }
            }
        }
    }
}