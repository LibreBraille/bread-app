# cargo-bread

`cargo bread package` builds a Bread app for HumanWare braille readers and packages it as an
`.ipk` for Cellshock's Entware: the program, a row in the firmware's menu (through bread-menuext)
and the D-Bus name the app owns.

```sh
cargo install --git ssh://git@github.com/LibreBraille/bread-app.git cargo-bread
cargo bread package                    # the crate's binary
cargo bread package --example tasks    # an example
```

It builds with `cargo zigbuild --release --target armv7-unknown-linux-gnueabihf.2.26`, stripped
(so it needs what bread-app's README lists for building), and writes
`target/bread/APP_VERSION_armv7-3.2.ipk`. `--binary PATH` packages a program built some other
way instead; `--revision N`, `--out DIR`, `-p`, `--bin` and `--manifest-path` do what they do in
cargo.

## What it reads

`[package.metadata.bread]` in the app's `Cargo.toml`; for an example,
`[package.metadata.bread.examples.NAME]`:

| Key | | |
|---|---|---|
| `id` | required | the menu activity, 100 to 65535 (see below) |
| `name` | required | the menu row: letters, digits, spaces and `._-+()`, at most 64 |
| `app` | the crate's name (`CRATE-EXAMPLE` for an example) | the package's name on the reader: `a-z`, digits and `-` |
| `service` | `com.humanware.app.` and `app` with `_` for `-` | the D-Bus name the app owns |
| `args` | none | fixed arguments, one word each |
| `daemon` | `true` | started at boot by its init script, as Cellshock's apps are; `false`: only from its menu row |
| `revision` | 1 | opkg's version is the crate's, `-`, and this |
| `description`, `maintainer` | the crate's | the package's |
| `depends` | none | packages besides `bread-app-runtime (>= 0.3-1)` and `bread-menuext (>= 0.1-3)` |
| `files` | none | `{ "path/in/opt/lib/APP" = "source/file" }`: data the app reads |

Everything is checked against what bread-menuext, the menu's XML, the runtime and the scripts
accept, since it all ends up in them.

## The app

The menu row and the init script start the app through `/opt/lib/APP/launch`, which sets
`BREAD_APP_NAME`, `BREAD_SERVICE` and `BREAD_ACTIVITY` and runs it with `bread-app-run`. Open the
app with them:

```rust
let options = Options::from_env().expect("started from its menu row");
let app = App::open(&Options { widgets: true, ..options })?;
```

## On the reader

| Path | |
|---|---|
| `/opt/lib/APP/PROGRAM` | the program |
| `/opt/lib/APP/launch` | its launcher (above) |
| `/opt/lib/APP/integrate.sh` | its menu integration |
| `/opt/etc/init.d/S81APP` | start (a daemon app), stop, restart |

Installing runs `integrate.sh install`, which is Cellshock's own apps' integration with this
app's names. It checks the firmware and model, refuses an activity or app id another app holds,
and writes:

- the menu row in `/mnt/profile/appmenu.xml` and the user's menu;
- the app config in `/mnt/profile/appsConfigs`;
- a launcher in `/usr/bin` (`bread-APP`);
- the D-Bus policy for `service` in `/etc/dbus-1/system.d`;
- bread-menuext's registry entry in `/opt/etc/bread-menu/apps.d`.

It records what it changed, and rolls back on any failure. Removing the package stops the app
and undoes it, keeping files changed since. An upgrade replaces the integration and restarts
the app. Menu changes take effect after a reboot.

Cellshock plans to ship one integrator in bread-menuext, so that a package carries a manifest
instead of its own `integrate.sh`. This tool will write that manifest once it exists.

## Activity ids

| Id | App |
|---|---|
| 1001 | Package Manager |
| 1004 | Braille Shell |
| 1005 | bread-ui's tasks example |
| 1100 to 1999 | apps meant for others: ask for one so they don't collide |
| 2000 to 65535 | your own and local builds |

The tool refuses 1001 and 1004. On the reader, `integrate.sh` refuses any id another installed
app holds.
