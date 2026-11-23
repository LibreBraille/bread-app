//! `cargo bread package`: build a Bread app for the reader and package it for Cellshock's
//! Entware, with its menu row and D-Bus name. See README.md.
mod config;
mod ipk;
mod scripts;

use config::{Config, Target};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// The reader's target, with the firmware's glibc (cargo-zigbuild's suffix).
const TARGET: &str = "armv7-unknown-linux-gnueabihf";
const GLIBC: &str = "2.26";

const USAGE: &str = "\
Build a Bread app for the reader and package it for Cellshock.

Usage: cargo bread package [OPTIONS]

Options:
      --bin NAME            the binary to package (when the crate has several)
      --example NAME        an example instead, from [package.metadata.bread.examples.NAME]
  -p, --package NAME        the package in a workspace
      --manifest-path PATH  its Cargo.toml
      --binary PATH         package this already-built program instead of building
      --revision N          the package revision (default: the metadata's, or 1)
      --out DIR             where to write the .ipk (default: TARGET_DIR/bread)
  -h, --help
";

struct Args {
    target: Target,
    package: Option<String>,
    manifest: Option<PathBuf>,
    binary: Option<PathBuf>,
    revision: Option<u32>,
    out: Option<PathBuf>,
}

fn main() -> ExitCode {
    // As `cargo bread ...`, cargo passes "bread" first.
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("bread") { args.remove(0); }
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => { eprintln!("error: {e}"); ExitCode::FAILURE }
    }
}

fn run(args: Vec<String>) -> Result<(), String> {
    let mut args = args.into_iter();
    match args.next().as_deref() {
        Some("package") => {}
        Some("-h" | "--help") | None => { print!("{USAGE}"); return Ok(()); }
        Some(other) => return Err(format!("unknown command {other}; try `cargo bread package`")),
    }
    let mut a = Args { target: Target::Bin(None), package: None, manifest: None, binary: None, revision: None, out: None };
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--bin" => a.target = Target::Bin(Some(value()?)),
            "--example" => a.target = Target::Example(value()?),
            "-p" | "--package" => a.package = Some(value()?),
            "--manifest-path" => a.manifest = Some(value()?.into()),
            "--binary" => a.binary = Some(value()?.into()),
            "--revision" => a.revision = Some(value()?.parse().map_err(|_| "--revision takes a number")?),
            "--out" => a.out = Some(value()?.into()),
            "-h" | "--help" => { print!("{USAGE}"); return Ok(()); }
            other => return Err(format!("unknown option {other}")),
        }
    }
    package(a)
}

fn cargo() -> Command { Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())) }

fn package(a: Args) -> Result<(), String> {
    let mut metadata = cargo();
    metadata.args(["metadata", "--format-version", "1", "--no-deps"]);
    if let Some(m) = &a.manifest { metadata.arg("--manifest-path").arg(m); }
    let meta: Value = serde_json::from_slice(&output(metadata)?).map_err(|e| format!("cargo metadata: {e}"))?;
    let package = find_package(&meta, &a)?;
    let config = Config::from_package(package, &a.target, a.revision)?;
    let target_dir = PathBuf::from(meta["target_directory"].as_str().ok_or("cargo metadata gave no target directory")?);

    let binary = match &a.binary {
        Some(path) => path.clone(),
        None => build(package, &a, &config, &target_dir)?,
    };
    let program = std::fs::read(&binary).map_err(|e| format!("{}: {e}", binary.display()))?;
    check_elf(&program).map_err(|e| format!("{}: {e}", binary.display()))?;
    let mut extra = Vec::new();
    for (to, from) in &config.files {
        let data = std::fs::read(from).map_err(|e| format!("{}: {e}", from.display()))?;
        extra.push((to.clone(), data, mode_of(from)));
    }
    let data = scripts::data(&config, program, extra);
    let size = data.values().map(|(d, _)| d.len()).sum();
    let ipk = ipk::package(&scripts::control(&config, size), &data)?;
    let out_dir = a.out.unwrap_or_else(|| target_dir.join("bread"));
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
    let out = out_dir.join(format!("{}_{}_armv7-3.2.ipk", config.app, config.version));
    std::fs::write(&out, ipk).map_err(|e| format!("{}: {e}", out.display()))?;
    println!("{}", out.display());
    eprintln!("menu row \"{}\" (activity {}), D-Bus name {}; the menu changes take effect after a reboot.",
              config.name, config.id, config.service);
    Ok(())
}

/// The package to build: named, or the one whose Cargo.toml is nearest the current directory.
fn find_package<'a>(meta: &'a Value, a: &Args) -> Result<&'a Value, String> {
    let packages = meta["packages"].as_array().ok_or("cargo metadata gave no packages")?;
    if let Some(name) = &a.package {
        return packages.iter().find(|p| p["name"] == name.as_str()).ok_or_else(|| format!("no package {name}"));
    }
    let manifest = match &a.manifest {
        Some(m) => m.canonicalize().map_err(|e| format!("{}: {e}", m.display()))?,
        None => {
            let mut locate = cargo();
            locate.args(["locate-project", "--message-format", "plain"]);
            PathBuf::from(String::from_utf8_lossy(&output(locate)?).trim())
        }
    };
    packages.iter().find(|p| p["manifest_path"].as_str().map(Path::new) == Some(&manifest))
        .or_else(|| (packages.len() == 1).then(|| &packages[0]))
        .ok_or_else(|| "several packages here; pass -p".into())
}

/// Builds the program with cargo-zigbuild for the reader's glibc, stripped.
fn build(package: &Value, a: &Args, config: &Config, target_dir: &Path) -> Result<PathBuf, String> {
    let mut zig = cargo();
    zig.args(["zigbuild", "--release", "--target", &format!("{TARGET}.{GLIBC}"), "--config", "profile.release.strip=\"symbols\"", "-p"])
        .arg(package["name"].as_str().unwrap_or_default());
    if let Some(m) = &a.manifest { zig.arg("--manifest-path").arg(m); }
    let dir = target_dir.join(TARGET).join("release");
    let built = match &a.target {
        Target::Example(name) => { zig.args(["--example", name]); dir.join("examples").join(name) }
        Target::Bin(_) => { zig.args(["--bin", &config.program]); dir.join(&config.program) }
    };
    let status = zig.status().map_err(|e| format!("cargo zigbuild: {e}"))?;
    if !status.success() {
        return Err("cargo zigbuild failed (it needs `cargo install --locked cargo-zigbuild`, Zig on PATH and \
                    `rustup target add armv7-unknown-linux-gnueabihf`)".into());
    }
    Ok(built)
}

fn output(mut command: Command) -> Result<Vec<u8>, String> {
    let out = command.output().map_err(|e| format!("{command:?}: {e}"))?;
    if !out.status.success() { return Err(String::from_utf8_lossy(&out.stderr).trim().to_string()); }
    Ok(out.stdout)
}

/// The reader runs 32-bit little-endian ARM programs.
fn check_elf(data: &[u8]) -> Result<(), String> {
    if data.len() < 20 || &data[..4] != b"\x7fELF" { return Err("not an ELF program".into()); }
    if data[4] != 1 || data[5] != 1 || u16::from_le_bytes([data[18], data[19]]) != 40 {
        return Err("not a 32-bit ARM program: build it for armv7-unknown-linux-gnueabihf".into());
    }
    Ok(())
}

#[cfg(unix)]
fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::metadata(path) { Ok(m) if m.permissions().mode() & 0o111 != 0 => 0o755, _ => 0o644 }
}
#[cfg(not(unix))]
fn mode_of(_: &Path) -> u32 { 0o644 }

#[cfg(test)]
mod tests {
    #[test]
    fn only_arm_programs_are_packaged() {
        let mut elf = vec![0u8; 64];
        elf[..4].copy_from_slice(b"\x7fELF");
        (elf[4], elf[5], elf[18]) = (1, 1, 40);
        assert!(super::check_elf(&elf).is_ok());
        elf[18] = 62;
        assert!(super::check_elf(&elf).is_err());
        assert!(super::check_elf(b"#!/bin/sh\n").is_err());
    }
}
