//! Tulpa dispatches tab actions concurrently. Serialize each read-modify-write
//! and publish a complete file so another reader never sees truncated JSON.
use std::path::{Path, PathBuf};

use computer_host::access::Rights;
use tokio::{fs, sync::Mutex};
use tulpa_plugin::Failure;

#[derive(Default)]
pub(super) struct Permissions {
    directory: Mutex<Option<PathBuf>>,
}

impl Permissions {
    pub async fn configure(&self, root: Option<PathBuf>) -> Result<(), Failure> {
        let root = root.ok_or_else(|| Failure::from("missing Tulpa plugin data directory".to_string()))?;
        *self.directory.lock().await = Some(root.join("users"));
        Ok(())
    }

    pub async fn mask(&self, user: i64) -> Rights {
        let directory = self.directory.lock().await;
        match directory.as_ref() {
            Some(dir) => Self::read(&dir.join(format!("{user}.json"))).await,
            None => Rights::none(),
        }
    }

    async fn read(path: &Path) -> Rights {
        match fs::read(path).await {
            Ok(data) => serde_json::from_slice(&data).unwrap_or_else(|_| Rights::none()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Rights::all(),
            Err(_) => Rights::none(),
        }
    }

    pub async fn set(&self, user: i64, action: &str, on: bool) -> Result<(), Failure> {
        let directory = self.directory.lock().await;
        let dir = directory.as_ref().ok_or_else(|| Failure::from("permissions not configured".to_string()))?;
        let path = dir.join(format!("{user}.json"));
        let mut mask = Self::read(&path).await;
        match action {
            "tree" => mask.tree = on,
            "shot" => mask.shot = on,
            "mouse" => mask.mouse = on,
            "keyboard" => mask.keyboard = on,
            _ => return Err(Failure::not_found(format!("no such action: {action}"))),
        }
        let tmp = path.with_extension("tmp");
        let io_error = |e: std::io::Error| Failure::from(e.to_string());
        fs::create_dir_all(dir).await.map_err(io_error)?;
        fs::write(&tmp, serde_json::to_vec(&mask).map_err(|e| Failure::from(e.to_string()))?).await.map_err(io_error)?;
        fs::rename(tmp, path).await.map_err(io_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn damaged_permissions_do_not_enable_desktop_access() {
        let temp = std::env::temp_dir().join(format!("computer-mask-{}.json", std::process::id()));
        assert_eq!(Permissions::read(&temp).await, Rights::all());
        std::fs::write(&temp, "{").unwrap();
        assert_eq!(Permissions::read(&temp).await, Rights::none());
        std::fs::write(&temp, r#"{"tree":true}"#).unwrap();
        assert_eq!(Permissions::read(&temp).await, Rights::none());
        std::fs::remove_file(temp).unwrap();
    }

    #[tokio::test]
    async fn simultaneous_switches_preserve_both_restrictions() {
        let root = std::env::temp_dir().join(format!("computer-switches-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let permissions = Permissions::default();
        permissions.configure(Some(root.clone())).await.unwrap();
        let (a, b) = tokio::join!(permissions.set(1, "shot", false), permissions.set(1, "keyboard", false));
        a.unwrap();
        b.unwrap();
        let rights = permissions.mask(1).await;
        assert!(!rights.shot && !rights.keyboard && rights.tree && rights.mouse);
        assert_eq!(permissions.mask(2).await, Rights::all());
        std::fs::remove_dir_all(root).unwrap();
    }
}
