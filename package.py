"""Reproducible source package, independent of local Cargo output and helper binaries."""
from hashlib import sha256
from pathlib import Path
import tomllib
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo


ROOT = Path(__file__).resolve().parent
SOURCES = (
    "plugin.toml", "LICENSE", "Cargo.toml", "Cargo.lock", "README.md", "AGENTS.md", "readme/preview.gif", "SKILL.md", "package.py",
    "crates/*/Cargo.toml", "crates/*/build.rs", "crates/*/src/**/*.rs",
    "crates/host/helpers/*.py", "crates/host/helpers/*.sh", "crates/host/helpers/*.xml",
    "crates/host/helpers/*.h", "crates/host/helpers/*.c",
    "tests/apps/*.c", "tests/apps/*.html", "tests/apps/*.py", "tests/scripts/*.py",
)


def main():
    manifest = tomllib.loads((ROOT / "plugin.toml").read_text())
    path = ROOT / "{name}-{subname}-{version}.tulpa".format(**manifest)
    files = sorted(file for pattern in SOURCES for file in ROOT.glob(pattern))
    for file in files:
        if not file.is_file() or file.resolve() != file:
            raise ValueError(f"expected regular source file: {file}")
        if file.name == "Cargo.toml" and file.parent.parent.name == "crates":
            if tomllib.loads(file.read_text())["package"]["version"] != manifest["version"]:
                raise ValueError(f"version mismatch: {file}")
    with ZipFile(path, "w") as archive:
        for file in files:
            entry = ZipInfo(file.relative_to(ROOT).as_posix())
            entry.external_attr = 0o100644 << 16
            archive.writestr(entry, file.read_bytes(), compress_type=ZIP_DEFLATED, compresslevel=9)
    print(sha256(path.read_bytes()).hexdigest(), path)


if __name__ == "__main__":
    main()
