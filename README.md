# bread-app

Safe Rust for the **Bread SDK**: apps on HumanWare braille readers (NLS eReader 3.1.0, Braille
Reader 2.6.0) through Cellshock's `libbread-app.so`. Built on
[bread-sys](https://github.com/LibreBraille/bread-sys); screens composed from these pieces come in
`bread-ui`.

- **`App`**: the open app, one per process. It can't leave the thread that opened it (it is
  neither `Send` nor `Sync`), and dropping it closes it with the firmware's handshake. Its methods
  cover:
  - the screen stack: lists, dialogs (messages, questions, choices, value dialogs, forms, the
    editor, the document reader, wait screens) and surfaces;
  - list rows and widgets (toggles, inline text fields, choices, status and progress rows);
  - drawing surfaces with `Frame` (translated text, panning, a cursor, a dot overlay);
  - speech, toasts, and the firmware's translations.

  Labels take plain text or a firmware message id (`bread_app::text::CLOSE` and the rest), which
  the firmware shows and speaks in the device's language. Failures are `Result`s carrying the
  runtime's message.
- **`Event`** (widget screens: activated, back, closed, answered, focused, menu) and **`Input`**
  (surfaces: commands, typed text, routing keys, raw keys, and `State`, meaning "draw the top
  surface again").
- **`Loop`**: runs the app with one-shot and repeating timers and watched file descriptors, and
  calls one function with each `Wake`. Keys arrive in order and in batches; a state change ends a
  batch, so the app redraws before the next key.

```rust
let app = App::open(&Options { widgets: true, ..Options::new("notes", "com.humanware.app.notes") })?;
let mut lp = Loop::new(app);
lp.app().rows(ROOT, &[Row::new(1, "hello"), Row::new(2, text::CLOSE)])?;
lp.run(|lp, wake| Ok(match wake {
    Wake::Event(Event::Activated { id: 2, .. }) => { lp.app().home()?; Flow::Quit }
    _ => Flow::Continue,
}))?;
```

`examples/demo.rs` tours all of it: a counter relabelled by a timer, a toggle, a question, a
surface with a marker drawn by the dot overlay, speech and close.

## Building

As for bread-sys (its README says why: the readers' FPU has no NEON and no d16-d31, so std is
built again for it on nightly): `rustup toolchain install nightly --component rust-src`, Zig on
`PATH`, `cargo install --locked cargo-zigbuild`, then

```sh
CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_RUSTFLAGS="-C target-feature=-neon,-d32,+vfp4d16" \
  cargo +nightly zigbuild -Z build-std=std,panic_abort --release \
  --target armv7-unknown-linux-gnueabihf.2.26 --example demo
```

`cargo bread package` (below) does this for an app, and checks the result.

bread-sys is a private LibreBraille repository fetched over SSH: build where your GitHub SSH key
works, or with `--config net.git-fetch-with-cli=true` if cargo's own SSH can't use your agent.
An app also needs the run path `/opt/lib/bread-app-runtime` (see bread-sys's README) and a
package that registers it with the firmware's menu: `cargo bread package` builds one (below).

## Packaging

`cargo-bread` (in this repository) builds an app for the reader and packages it as an `.ipk`
for Cellshock's Entware, with its menu row (through bread-menuext) and its D-Bus name:

```sh
cargo install --git ssh://git@github.com/LibreBraille/bread-app.git cargo-bread
cargo bread package                  # the package's binary
cargo bread package --example tasks  # or an example
```

It reads `[package.metadata.bread]` from the app's `Cargo.toml` (for an example,
`[package.metadata.bread.examples.NAME]`):

```toml
[package.metadata.bread]
app-id = "com.example.my-app"        # a reverse-DNS name of your own
name = "my app"                      # the menu row
# app = "my-app"                     # the package name on the reader (default: the crate's)
# service = "my_app"                 # D-Bus name com.humanware.app.my_app (default: from `app`)
```

The package registers the app with bread-menu (bread-sdk's menu extension), which allocates its
activity and passes it in `BREAD_ACTIVITY`; activity 0 in `Options` reads it (bread-app-runtime
0.3-4 and later). `Options::from_env()` also reads the name and D-Bus name the package's
launcher sets. See `cargo-bread/README.md` for everything else it takes and what the package
does on the reader.

## The event loop and the firmware

The runtime pumps the firmware from `bread_app_poll`. Between turns, `Loop` sleeps until
something happens: it waits on the runtime's descriptors (`App::poll_fds`: a wake-up descriptor the
firmware's key thread and callbacks signal, and the D-Bus connections) together with the watched
ones, until the earliest of its timers and the runtime's own next deadline, and then polls with
zero. An idle app doesn't wake at all. This needs bread-app-runtime 0.3-5.

## Testing

`cargo test` covers the conversions and the timers on the host. The demo has been run against the
real 3.1.0 firmware in bread-uitest's simulator (every feature above) and checked on an NLS
eReader 3.1.0 (`--sdk-abi`, `--probe`).
