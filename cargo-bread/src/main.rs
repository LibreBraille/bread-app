//! `cargo bread build`: build a Bread app's program for the readers' FPU, check it has nothing the
//! FPU lacks, and strip it, for a breadpkg recipe to package. `cargo bread check` checks a program
//! built some other way. See README.md.
mod config;
mod fpscan;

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
Build a Bread app's program for the reader, for a breadpkg recipe to package.

Usage: cargo bread build [OPTIONS]
       cargo bread check [OPTIONS] PROGRAM

build builds the program for the readers' FPU, refuses it if it has instructions the FPU lacks,
strips it and writes it to --out. check only checks PROGRAM, an unstripped build made some other
way (checked-simd comes from the crate's metadata).

Options:
      --bin NAME            the binary (when the crate has several)
      --example NAME        an example instead
  -p, --package NAME        the package in a workspace
      --manifest-path PATH  its Cargo.toml
      --toolchain NAME      the nightly toolchain to build with (default: nightly)
  -o, --out PATH            where to write the stripped program (default: TARGET_DIR/bread/PROGRAM)
  -h, --help
";

struct Args {
    target: Target,
    package: Option<String>,
    manifest: Option<PathBuf>,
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
    let command = match args.next().as_deref() {
        Some(c @ ("build" | "check")) => c.to_string(),
        Some("package") => return Err("`cargo bread package` is gone: an app's package is a breadpkg recipe now, whose \
            pipeline runs `cargo bread build` (see cargo-bread's README)".into()),
        Some("-h" | "--help") | None => { print!("{USAGE}"); return Ok(()); }
        Some(other) => return Err(format!("unknown command {other}; try `cargo bread build`")),
    };
    let mut a = Args { target: Target::Bin(None), package: None, manifest: None, out: None, toolchain: "nightly".into() };
    let mut program = None;
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--bin" => a.target = Target::Bin(Some(value()?)),
            "--example" => a.target = Target::Example(value()?),
            "-p" | "--package" => a.package = Some(value()?),
            "--manifest-path" => a.manifest = Some(value()?.into()),
            "-o" | "--out" => a.out = Some(value()?.into()),
            "--toolchain" => a.toolchain = value()?,
            "-h" | "--help" => { print!("{USAGE}"); return Ok(()); }
            other if command == "check" && program.is_none() && !other.starts_with('-') => program = Some(PathBuf::from(other)),
            other => return Err(format!("unknown option {other}")),
        }
    }
    match (command.as_str(), program) {
        ("check", Some(program)) => check(a, &program),
        ("check", None) => Err("cargo bread check needs the program to check".into()),
        _ => build_program(a),
    }
}

fn cargo() -> Command { Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())) }

/// The package's metadata, its config, and cargo's target directory.
fn load(a: &Args) -> Result<(Value, Config, PathBuf), String> {
    let mut metadata = cargo();
    metadata.args(["metadata", "--format-version", "1", "--no-deps"]);
    if let Some(m) = &a.manifest { metadata.arg("--manifest-path").arg(m); }
    let meta: Value = serde_json::from_slice(&output(metadata)?).map_err(|e| format!("cargo metadata: {e}"))?;
    let package = find_package(&meta, a)?.clone();
    let config = Config::from_package(&package, &a.target)?;
    let target_dir = PathBuf::from(meta["target_directory"].as_str().ok_or("cargo metadata gave no target directory")?);
    Ok((package, config, target_dir))
}

fn build_program(a: Args) -> Result<(), String> {
    let (package, config, target_dir) = load(&a)?;
    let (binary, objcopy) = build(&package, &a, &config, &target_dir)?;
    let program = std::fs::read(&binary).map_err(|e| format!("{}: {e}", binary.display()))?;
    check_elf(&program).map_err(|e| format!("{}: {e}", binary.display()))?;
    check_fpu(&program, &config).map_err(|e| format!("{}: {e}", binary.display()))?;
    let out = a.out.clone().unwrap_or_else(|| target_dir.join("bread").join(&config.program));
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    strip(&objcopy, &binary, &out)?;
    println!("{}", out.display());
    Ok(())
}

fn check(a: Args, path: &Path) -> Result<(), String> {
    let (_, config, _) = load(&a)?;
    let program = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    check_elf(&program).map_err(|e| format!("{}: {e}", path.display()))?;
    check_fpu(&program, &config).map_err(|e| format!("{}: {e}", path.display()))?;
    eprintln!("{}: nothing the readers' FPU lacks", path.display());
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

/// The program without its symbols and debug information, at OUT.
fn strip(objcopy: &Path, binary: &Path, out: &Path) -> Result<(), String> {
    let status = Command::new(objcopy).arg("--strip-all").arg(binary).arg(out).status()
        .map_err(|e| format!("{}: {e}", objcopy.display()))?;
    if !status.success() { return Err(format!("llvm-objcopy --strip-all {} failed", binary.display())); }
    Ok(())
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
    text.push_str("\nBuild it with `cargo bread build`, which builds std for the reader. A function that checks \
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

#[cfg(test)]
mod tests {
    #[test]
    fn only_arm_programs_are_taken() {
        let mut elf = vec![0u8; 64];
        elf[..4].copy_from_slice(b"\x7fELF");
        (elf[4], elf[5], elf[18]) = (1, 1, 40);
        assert!(super::check_elf(&elf).is_ok());
        elf[18] = 62;
        assert!(super::check_elf(&elf).is_err());
        assert!(super::check_elf(b"#!/bin/sh\n").is_err());
    }
}
