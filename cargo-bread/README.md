# cargo-bread

`cargo bread package` builds a Bread app for HumanWare braille readers and packages it as an
`.ipk` for Cellshock's Entware: the program and its registry entry for bread-menu (bread-sdk's
menu extension), which gives it a row in the firmware's menu, an activity and its D-Bus name.

```sh
cargo install --git ssh://git@github.com/LibreBraille/bread-app.git cargo-bread
cargo bread package                    # the crate's binary
cargo bread package --example tasks    # an example
```

It needs Zig on `PATH`, `cargo install --locked cargo-zigbuild`, and
`rustup toolchain install nightly --component rust-src --component llvm-tools`. It writes
`target/bread/APP_VERSION_armv7-3.2.ipk`. `--binary PATH` packages a program built some other
way instead; `--toolchain NAME` builds with another nightly; `--revision N`, `--out DIR`, `-p`,
`--bin` and `--manifest-path` do what they do in cargo.

The package passes `breadpkg lint`, and `breadpkg feed` takes it into an Openbread feed for its
targets. `cargo test -p cargo-bread` runs the generated registry entry through bread-sdk's
`bread-menu` on a fake reader when a bread-sdk checkout is beside this repository (or in
`BREAD_SDK`).

## The readers' FPU

Every supported reader is a SAMA5D3, a Cortex-A5 whose FPU is VFPv4-D16: no NEON, and only
registers d0-d15. Rust's armv7 target uses d16-d31, and so does its prebuilt std (its u64-to-f64
conversion, for one); on the reader those instructions stop the program with SIGILL. So the tool
builds with

```sh
cargo +nightly zigbuild -Z build-std=std,panic_abort --release --target armv7-unknown-linux-gnueabihf.2.26
```

with `-C target-feature=-neon,-d32,+vfp4d16` added to the app's own target rustflags (or to
`RUSTFLAGS`, when that's set, since it replaces them; a `build.rustflags` gives way to target
rustflags in Cargo, so put an app's flags under `[target.armv7-unknown-linux-gnueabihf]`).
It doesn't set `-C target-cpu`: cargo-zigbuild would pass it to Zig as `-mcpu=cortex_a5`, which
brings NEON into the memcpy and unwinder Zig links in.

Then, before stripping the program, it decodes its code (ARM and Thumb, by its mapping
symbols) and refuses it if any instruction is NEON or names d16-d31, listing the functions. Two
kinds are let through: the unwinder's save and restore of d16-d31, which run only for frames that
saved them, and functions listed in `checked-simd`, for crates that check the CPU before using
NEON (ring does):

```toml
[package.metadata.bread]
# ring 0.17, through rustls or QUIC:
checked-simd = ["ring_core_*neon*", "ring_core_*NEON*", "ring_core_*vpaes_*", "ring_core_*bsaes_*", "_vpaes_*", "_bsaes_*"]
```

Each instruction is placed by the symbols before it: the function holding it, or, for
assembly whose functions have no size, the nearest function and any labels after it (ring's
`._mainloop in ring_core_0_17_14__x25519_NEON`). A pattern may match the function or a label.

A program passed with `--binary` is checked too; without its symbol table the check can't tell
ARM from Thumb code or data, so pass an unstripped build.

## What it reads

`[package.metadata.bread]` in the app's `Cargo.toml`; for an example,
`[package.metadata.bread.examples.NAME]`:

| Key | | |
|---|---|---|
| `app-id` | required | the registry's `app_id`: a reverse-DNS name of your own, such as `com.example.notes` (1 to 96 letters, digits and `._-`, not `com.humanware.`) |
| `name` | required | the menu row and Baker's name for the activity: letters, digits, spaces and `._-+()`, at most 64 |
| `menu` | `true` | `false`: no menu row (an app another app opens) |
| `id` | allocated | a fixed activity, 100 to 65535 but not 1000 to 1999 (system apps'); best left out |
| `app` | the crate's name (`CRATE-EXAMPLE` for an example) | the package's name on the reader: `a-z`, digits and `-` |
| `service` | `app` with `_` for `-` | the registry's `service`: the app owns `com.humanware.app.SERVICE` (`a-z`, digits and `_`, at most 48; the full name is accepted too) |
| `extensions` | none | file types the file manager opens in the app, such as `[".md", ".org"]` |
| `extensions-mode` | `"fallback"` | `"override"`: take those types from the stock apps too |
| `args` | none | fixed arguments, one word each |
| `daemon` | `true` | started at boot by its init script, as Cellshock's apps are; `false`: only from the menu |
| `targets` | all three | the firmware it installs on, by Openbread's names: `braille-reader-2.6.0`, `nls-ereader-3.0.1`, `nls-ereader-3.1.0` |
| `revision` | 1 | opkg's version is the crate's, `-`, and this |
| `description`, `maintainer`, `license` | the crate's | the package's |
| `depends` | none | packages besides `bread-app-runtime (>= 0.3-5)` and `bread-menuext (>= 0.3-1)` |
| `files` | none | `{ "path/in/opt/lib/APP" = "source/file" }`: data the app reads |
| `checked-simd` | none | functions that use NEON only after checking the CPU (see above) |

Everything is checked against what bread-menu and the scripts accept, since one bad value makes
bread-menu reject the whole registry entry. A daemon without a menu row needs a fixed `id`
(below).

## The app

Open the app on activity 0, which is the number Baker and bread-menu's launcher pass in
`BREAD_ACTIVITY`:

```rust
let options = Options::from_env().expect("started by its package's launcher");
let app = App::open(&Options { widgets: true, ..options })?;
```

`Options::from_env` reads the name and D-Bus name the launcher sets (`BREAD_APP_NAME`,
`BREAD_SERVICE`); `Options::new(name, service)` is the same with them written in.

## On the reader

| Path | |
|---|---|
| `/opt/lib/APP/PROGRAM` | the program |
| `/opt/lib/APP/launch` | its launcher, the registry's `exec` (above) |
| `/opt/etc/bread-menu/apps.d/APP.conf` | its registry entry |
| `/opt/etc/init.d/S81APP` | start (a daemon app), stop, restart |

The control file carries `License` and `Bread-Targets`, and `preinst` refuses other firmware,
as breadpkg's packages do. `postinst` runs `bread-menu sync --require SERVICE`, which allocates
the activity and generates the menu row, the `/usr/bin/bread-SERVICE` launcher (with `_` as
`-`), the app's configuration and its D-Bus policy, and rolls back on failure; then it restarts
the app, so an upgrade replaces the running copy. Removing the package stops the app and syncs
without the entry, as bread-sdk's packaging rules say. Menu changes take effect after a reboot.

The init script starts a daemon through bread-menu's launcher, the only place outside Baker that
knows an allocated activity (S61bread-menuext syncs before it at boot). With a fixed `id`, it
runs `launch`, which passes that id.

Packages from earlier versions of this tool carried their own `integrate.sh`; upgrading one
runs the old script's `remove` first, so bread-menu takes over cleanly.
