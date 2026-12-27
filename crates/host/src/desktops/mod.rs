//! Only the local host selects a driver. Listing names never opens a session.
mod atspi;
mod fake;
mod hypr;
mod session;
mod wayland;

use crate::platform::Platform;
pub use fake::Fake;
pub use hypr::Hypr;

struct Driver {
    name: &'static str,
    open: fn() -> Result<Box<dyn Platform>, String>,
}

const DRIVERS: &[Driver] = &[
    Driver {
        name: "hyprland",
        open: || Ok(Box::new(Hypr::detect()?)),
    },
    Driver {
        name: "fake",
        open: || Ok(Box::new(Fake::new())),
    },
];

pub fn desktop_names() -> impl Iterator<Item = &'static str> {
    DRIVERS.iter().map(|driver| driver.name)
}

pub(super) fn open(name: Option<&str>) -> Result<Box<dyn Platform>, String> {
    let name = name.unwrap_or("hyprland");
    let driver = DRIVERS.iter().find(|driver| driver.name == name)
        .ok_or_else(|| format!("unknown desktop {name:?}, available: {}", desktop_names().collect::<Vec<_>>().join(", ")))?;
    (driver.open)()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_unknown_names_never_fall_back() {
        let names = desktop_names().collect::<std::collections::HashSet<_>>();
        assert_eq!(names.len(), DRIVERS.len());
        assert!(names.contains("hyprland"));
        assert!(open(Some("")).is_err());
        assert!(open(Some("fkae")).is_err());
        assert!(open(Some("fake")).unwrap().windows().is_ok());
    }
}
