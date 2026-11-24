//! `cargo bread package`: build a Bread app for the reader and package it for Cellshock's
//! Entware, with its bread-menu registry entry (menu row, activity, D-Bus name). See README.md.
mod config;
mod fpscan;
mod ipk;
mod scripts;

use config::{Config, Target};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// The reader's target, with the firmware's glibc (cargo-zigbuild's suffix).
const TARGET: &str = "armv7-unknown-linux-gnueabihf";
const GLIBC: &str = "2.26";
/// The readers' Cortex-A5 has VFPv4-D16: no NEON, no d16-d31. Rust's armv7 code, and its
/// prebuilt std, use d16-d31, so std is built again with these. No target-cpu: cargo-zigbuild
/// would hand it to Zig as -mcpu=cortex_a5, whose NEON then reaches Zig's memcpy and unwinder;
/// left alone, it gives Zig generic+v7a+vfp3-d32+thumb2-neon.
const RUSTFLAGS: [&str; 2] = ["-C", "target-feature=-neon,-d32,+vfp4d16"];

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
      --toolchain NAME      the nightly toolchain to build with (default: nightly)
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
    toolchain: String,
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
    let mut a = Args { target: Target::Bin(None), package: None, manifest: None, binary: None, revision: None, out: None,
        toolchain: "nightly".into() };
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
            "--toolchain" => a.toolchain = value()?,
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

    let (binary, objcopy) = match &a.binary {
        Some(path) => (path.clone(), None),
        None => { let (binary, objcopy) = build(package, &a, &config, &target_dir)?; (binary, Some(objcopy)) }
    };
    let mut program = std::fs::read(&binary).map_err(|e| format!("{}: {e}", binary.display()))?;
    check_elf(&program).map_err(|e| format!("{}: {e}", binary.display()))?;
    check_fpu(&program, &config).map_err(|e| format!("{}: {e}", binary.display()))?;
    if let Some(objcopy) = objcopy { program = strip(&objcopy, &binary)?; }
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
    let activity = config.id.map_or("allocated on install".into(), |id| id.to_string());
    let row = if config.menu { format!("menu row \"{}\"", config.name) } else { "no menu row".into() };
    eprintln!("{} ({row}, activity {activity}), D-Bus name {}; menu changes take effect after a reboot.",
              config.app_id, config.bus_name());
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

/// Builds the program with cargo-zigbuild for the reader's glibc and FPU, std included, keeping
/// its symbols for the FPU check. Gives the program and the toolchain's llvm-objcopy to strip it.
fn build(package: &Value, a: &Args, config: &Config, target_dir: &Path) -> Result<(PathBuf, PathBuf), String> {
    let install = format!("rustup toolchain install {} --component rust-src --component llvm-tools", a.toolchain);
    let sysroot = Command::new("rustup").args(["run", &a.toolchain, "rustc", "--print", "sysroot"]).output()
        .map_err(|e| format!("rustup: {e} (building std for the reader needs rustup's {} toolchain: {install})", a.toolchain))?;
    if !sysroot.status.success() { return Err(format!("no {} toolchain: {install}", a.toolchain)); }
    let sysroot = PathBuf::from(String::from_utf8_lossy(&sysroot.stdout).trim());
    if !sysroot.join("lib/rustlib/src/rust/library").is_dir() { return Err(format!("{} has no rust-src: {install}", a.toolchain)); }
    let version = Command::new("rustup").args(["run", &a.toolchain, "rustc", "-vV"]).output().map_err(|e| format!("rustc: {e}"))?;
    let host = String::from_utf8_lossy(&version.stdout).lines().find_map(|l| l.strip_prefix("host: ").map(str::to_string))
        .ok_or("rustc -vV gave no host")?;
    let objcopy = sysroot.join("lib/rustlib").join(host).join("bin").join(if cfg!(windows) { "llvm-objcopy.exe" } else { "llvm-objcopy" });
    if !objcopy.is_file() { return Err(format!("{} has no llvm-tools: {install}", a.toolchain)); }
    let mut zig = Command::new("rustup");
    zig.args(["run", &a.toolchain, "cargo", "zigbuild", "-Z", "build-std=std,panic_abort", "--release",
              "--target", &format!("{TARGET}.{GLIBC}"), "--config", "profile.release.strip=\"none\""]);
    // Cargo's own, which would be the toolchain this was run from.
    for var in ["CARGO", "RUSTC", "RUSTDOC", "RUSTUP_TOOLCHAIN"] { zig.env_remove(var); }
    // Added to the app's own flags: RUSTFLAGS takes the place of config files' flags, so add
    // them there when it's set, else to the target's in the config.
    if let Some(flags) = std::env::var_os("CARGO_ENCODED_RUSTFLAGS") {
        let mut flags = flags.into_string().map_err(|_| "CARGO_ENCODED_RUSTFLAGS isn't UTF-8")?;
        for f in RUSTFLAGS { if !flags.is_empty() { flags.push('\x1f'); } flags.push_str(f); }
        zig.env("CARGO_ENCODED_RUSTFLAGS", flags);
    } else if let Some(flags) = std::env::var_os("RUSTFLAGS") {
        let flags = flags.into_string().map_err(|_| "RUSTFLAGS isn't UTF-8")?;
        zig.env("RUSTFLAGS", format!("{flags} {}", RUSTFLAGS.join(" ")));
    } else {
        let list: Vec<String> = RUSTFLAGS.iter().map(|f| format!("{f:?}")).collect();
        zig.args(["--config", &format!("target.{TARGET}.rustflags=[{}]", list.join(", "))]);
    }
    zig.arg("-p").arg(package["name"].as_str().unwrap_or_default());
    if let Some(m) = &a.manifest { zig.arg("--manifest-path").arg(m); }
    let dir = target_dir.join(TARGET).join("release");
    let built = match &a.target {
        Target::Example(name) => { zig.args(["--example", name]); dir.join("examples").join(name) }
        Target::Bin(_) => { zig.args(["--bin", &config.program]); dir.join(&config.program) }
    };
    let status = zig.status().map_err(|e| format!("cargo zigbuild: {e}"))?;
    if !status.success() {
        return Err(format!("cargo zigbuild failed (it needs `cargo install --locked cargo-zigbuild`, Zig on PATH, and \
                    {install})"));
    }
    Ok((built, objcopy))
}

/// The program without its symbols and debug information.
fn strip(objcopy: &Path, binary: &Path) -> Result<Vec<u8>, String> {
    let out = binary.with_extension("stripped");
    let status = Command::new(objcopy).arg("--strip-all").arg(binary).arg(&out).status()
        .map_err(|e| format!("{}: {e}", objcopy.display()))?;
    if !status.success() { return Err(format!("llvm-objcopy --strip-all {} failed", binary.display())); }
    let data = std::fs::read(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let _ = std::fs::remove_file(&out);
    Ok(data)
}

/// Refuses what the reader's FPU would stop on (see fpscan).
fn check_fpu(program: &[u8], config: &Config) -> Result<(), String> {
    let report = fpscan::scan(program, &config.checked_simd)?;
    if report.findings.is_empty() { return Ok(()); }
    let mut text = format!("{} instruction(s) the readers' Cortex-A5 lacks (VFPv4-D16: no NEON, no d16-d31); \
        it would stop with SIGILL there:", report.findings.len());
    let mut seen = Vec::new();
    for f in &report.findings {
        let place = f.function.clone().unwrap_or_else(|| format!("{:#x}", f.addr));
        if seen.contains(&(place.clone(), f.kind)) { continue; }
        if seen.len() == 12 { text.push_str("\n  ..."); break; }
        text.push_str(&format!("\n  {}: {} at {:#x}", place, f.kind, f.addr));
        seen.push((place, f.kind));
    }
    text.push_str("\nBuild it with `cargo bread package`, which builds std for the reader. A function that checks \
        the CPU before using NEON, as ring's do, can be listed in `checked-simd`.");
    if !report.symbols { text.push_str("\n(It has no symbol table, so data in its code may have been read as code: pass an unstripped build.)"); }
    Err(text)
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
