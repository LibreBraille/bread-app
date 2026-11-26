# cargo-bread

`cargo bread build` builds a Bread app's program for HumanWare braille readers: for their FPU,
with the firmware's glibc, checked for instructions the FPU lacks, and stripped. Packaging it is
[breadpkg](https://github.com/LibreBraille/breadpkg)'s: the app's recipe runs `cargo bread build`
and installs the program, and breadpkg's `menu` and `boot` steps give it its menu row, D-Bus name
and boot hook.

```sh
cargo install --git ssh://git@github.com/LibreBraille/bread-app.git cargo-bread
cargo bread build                                  # the crate's binary
cargo bread build --example tasks -o dist/tasks    # an example
```

It needs Zig on `PATH`, `cargo install --locked cargo-zigbuild`, and
`rustup toolchain install nightly --component rust-src --component llvm-tools`. It writes the
stripped program to `-o PATH` (default `target/bread/PROGRAM`) and prints where. `--toolchain
NAME` builds with another nightly; `--bin`, `-p` and `--manifest-path` do what they do in cargo.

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

`cargo bread check PROGRAM` runs the same check on a program built some other way; without its
symbol table the check can't tell ARM from Thumb code or data, so pass an unstripped build.

## What it reads

Only `checked-simd`, in `[package.metadata.bread]` or, for an example,
`[package.metadata.bread.examples.NAME]` (see above). Everything about the package is the
recipe's. Before 0.2 this tool packaged apps itself (`cargo bread package`), from more keys in
that table; it now refuses them, pointing here.

## The app's recipe

A `package.yaml` beside the app's `Cargo.toml`, for `breadpkg build`:

```yaml
package:
  name: notes
  version: "0.2.0-1"
  arch: armv7-3.2
  abi: firmware
  description: Notes on the braille display.
  maintainer: Your Name <you@example.com>
  license: MIT
  reboot-required: true
  depends:
    - bread-app-runtime >= 0.3-5
    - bread-menuext >= 0.3-2
  targets: [braille-reader-2.6.0, nls-ereader-3.0.1, nls-ereader-3.1.0]

pipeline:
  - runs: cargo bread build --manifest-path $workdir/Cargo.toml -o $srcdir/notes
  - uses: install
    with: {from: $srcdir/notes, to: /opt/lib/notes/notes, mode: "0755"}
  - uses: menu
    with:
      app_id: com.example.notes
      name: notes
      exec: /opt/bin/bread-app-run /opt/lib/notes/notes
      service: notes
  - uses: boot
```

- `bread-app-runtime >= 0.3-5`: bread-app needs it.
- `bread-menuext >= 0.3-2`: its launcher passes the app's D-Bus name and name, which
  `Options::from_env` reads.
- `boot` starts the app at boot; `with: {start: menu}` leaves that to the menu, where Baker
  starts it when it is first chosen. Either way removing the package stops it, and an upgrade
  restarts it.

See breadpkg's `docs/recipe.md` for the steps' fields (a menu entry's file types, a fixed
activity, an app without a menu row).

## The app

Open the app on activity 0, the number Baker and bread-menu's launcher pass in
`BREAD_ACTIVITY`, with the name and D-Bus name the launcher passes in `BREAD_APP_NAME` and
`BREAD_SERVICE` (bread-menuext 0.3-2):

```rust
let options = Options::from_env().expect("started by bread-menu's launcher");
let app = App::open(&Options { widgets: true, ..options })?;
```

`Options::new(name, service)` is the same with them written in.
