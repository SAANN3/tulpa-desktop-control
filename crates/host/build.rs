use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let helpers = manifest.join("helpers");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let window = helpers.join("window");
    let status = Command::new("sh").current_dir(&helpers)
        .arg("build-window.sh").arg(&out).status();
    if status.is_ok_and(|s| s.success()) {
        std::fs::copy(out.join("window"), &window).expect("install window helper");
    } else {
        let _ = std::fs::remove_file(window);
        println!("cargo:warning=window capture needs wayland-scanner and wayland-protocols");
    }
    for source in ["window.c", "hyprland-toplevel-mapping-v1.xml", "build-window.sh"] {
        println!("cargo:rerun-if-changed=helpers/{source}");
    }
    let pointer = helpers.join("pointer");
    let keys = helpers.join("keys");
    let status = Command::new("gcc")
        .args(["-O2", "-o"])
        .arg(&pointer)
        .arg(helpers.join("driver.c"))
        .arg(helpers.join("pointer.c"))
        .args(["-I"])
        .arg(&helpers)
        .args(["-lwayland-client"])
        .status();
    if !status.map(|s| s.success()).unwrap_or(false) {
        let _ = std::fs::remove_file(&pointer);
        println!("cargo:warning=virtual pointer helper did not build; pointer actions will report that");
    }
    let status = Command::new("gcc").args(["-O2", "-o"]).arg(&keys).arg(helpers.join("keys.c")).status();
    if !status.map(|s| s.success()).unwrap_or(false) {
        let _ = std::fs::remove_file(&keys);
        println!("cargo:warning=uinput helper did not build; key holds will report that");
    }
    println!("cargo:rerun-if-changed=helpers/driver.c");
    println!("cargo:rerun-if-changed=helpers/keys.c");
    println!("cargo:rerun-if-changed=helpers/pointer.c");
    println!("cargo:rerun-if-changed=helpers/pointer.h");
}
