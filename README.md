# bread-app

Safe Rust for the **Bread SDK**: apps on HumanWare braille readers (NLS eReader 3.1.0, Braille
Reader 2.6.0) through bread-sdk's `libbread-app.so`. Built on
[bread-sys](https://github.com/LibreBraille/bread-sys); screens composed from these pieces come in
`bread-ui`.

- **`App`**: the open app, one per process. It can't leave the thread that opened it (it is
  neither `Send` nor `Sync`), and dropping it closes it with the firmware's handshake. Its methods
  cover:
  - the screen stack: lists, dialogs (messages, questions, choices, value dialogs, forms, the
    editor, the document reader, wait screens) and surfaces;
  - list rows and widgets (toggles, inline text fields, choices, status and progress rows);
  - drawing surfaces with `Frame` (translated text, panning, a cursor, a dot overlay);
  - speech, toasts, and the firmware's translations;
  - typing on a surface: untranslated cells to back-translate together, the firmware's names for
    editing keys, frame serials to match routing keys to what was shown, and lost-input counts;
  - launch arguments, such as the file the file manager opened the app with;
  - the firmware's document editor, the stock text and braille editors' own (`App::doc` and the
    `doc_*` calls: text, cursor, selection, find and replace, clipboard, bookmarks, BRF pages), and
    six-key entry on QWERTY models (`App::perkins`), from bread-app-runtime 0.4-1;
  - the stock editors' file picker (`App::pick_file` with a `Pick`: open, folder or save, with
    the browser's menu and encodings; the answer is a `Picked`), and the firmware's file rules
    (`file_name`, `storage`, `file_sort`, `file_alias`), from 0.4-2;
  - device facts (`App::device`) and the firmware's encodings (`App::encodings`), from 0.4-3.
- **`Braille`**: a line translated as the display shows it, with the cell each character starts and
  the characters each cell belongs to, for an editor's cursor and routing keys.

  Labels take plain text or a firmware message id (`bread_app::text::CLOSE` and the rest), which
  the firmware shows and speaks in the device's language. Failures are `Result`s carrying the
  runtime's message.
- **`Event`** (widget screens: activated, back, closed, answered, focused, menu; a document's
  changed state and cursor; a picker's renamed or deleted file) and **`Input`**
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

`cargo bread build` (below) does this for an app, and checks the result.

bread-sys is a private LibreBraille repository fetched over SSH: build where your GitHub SSH key
works, or with `--config net.git-fetch-with-cli=true` if cargo's own SSH can't use your agent.
An app also needs the run path `/opt/lib/bread-app-runtime` (see bread-sys's README) and a
package that registers it with the firmware's menu (below).

## Packaging

An app's package is a [breadpkg](https://github.com/LibreBraille/breadpkg) recipe. `cargo-bread`
(in this repository) builds the program for the readers' FPU and checks it, and the recipe's
`menu` and `boot` steps give the app its menu row, D-Bus name and boot hook:

```sh
cargo install --git ssh://git@github.com/LibreBraille/bread-app.git cargo-bread
breadpkg build      # in the app's directory, whose package.yaml runs `cargo bread build`
```

See `cargo-bread/README.md` for the recipe. bread-menu (bread-sdk's menu extension) allocates the
app's activity, and its launcher passes it in `BREAD_ACTIVITY`, which activity 0 in `Options` reads
(bread-app-runtime 0.3-4 and later), and the app's name and D-Bus name in `BREAD_APP_NAME` and
`BREAD_SERVICE`, which `Options::from_env()` reads (bread-menuext 0.3-2).

## The event loop and the firmware

The runtime pumps the firmware from `bread_app_poll`. Between turns, `Loop` sleeps until
something happens: it waits on the runtime's descriptors (`App::poll_fds`: a wake-up descriptor the
firmware's key thread and callbacks signal, and the D-Bus connections) together with the watched
ones, until the earliest of its timers and the runtime's own next deadline, and then polls with
zero. An idle app doesn't wake at all. This needs bread-app-runtime 0.3-7.

## Testing

`cargo test` covers the conversions and the timers on the host. The demo has been run against the
real 3.1.0 firmware in bread-uitest's simulator (every feature above) and checked on an NLS
eReader 3.1.0 (`--sdk-abi`, `--probe`).
