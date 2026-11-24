//! What goes in the package besides the program: its launcher, its bread-menu registry entry,
//! its init script and opkg's scripts, laid out as Cellshock's own apps are and following
//! bread-sdk's packaging rules (docs/app-development.md, "Packaging").
use crate::config::{Config, TARGETS};
use crate::ipk::Files;

const BREAD_MENU: &str = "/opt/lib/bread-menuext/bread-menu";

/// The program's file, the app's own files, its registry entry and its init script, by path on
/// the reader.
pub fn data(config: &Config, program: Vec<u8>, extra: Vec<(String, Vec<u8>, u32)>) -> Files {
    let dir = config.dir();
    let rel = &dir[1..];
    let mut files = Files::new();
    files.insert(format!("{rel}/{}", config.program), (program, 0o755));
    files.insert(format!("{rel}/launch"), (launch(config).into_bytes(), 0o755));
    files.insert(registry_path(config)[1..].to_string(), (registry(config).into_bytes(), 0o644));
    files.insert(format!("opt/etc/init.d/{}", init_name(config)), (init(config).into_bytes(), 0o755));
    for (to, data, mode) in extra { files.insert(format!("{rel}/{to}"), (data, mode)); }
    files
}

/// opkg's control file and scripts.
pub fn control(config: &Config, installed_size: usize) -> Files {
    let license = config.license.as_ref().map(|l| format!("License: {l}\n")).unwrap_or_default();
    let control = format!("Package: {}\nVersion: {}\nArchitecture: armv7-3.2\nSection: utils\nPriority: optional\n\
        Maintainer: {}\nDepends: {}\n{license}Reboot-Required: yes\nBread-Targets: {}\nDescription: {}\nInstalled-Size: {installed_size}\n",
        config.app, config.version, config.maintainer, config.depends.join(", "), config.targets.join(" "), config.description);
    let (dir, init, app, service) = (config.dir(), format!("/opt/etc/init.d/{}", init_name(config)), &config.app, &config.service);
    let guard = "set -eu\n[ -z \"${IPKG_INSTROOT:-${OPKG_INSTROOT:-}}\" ] || exit 0\n";
    let what = if config.menu { "menu entry" } else { "registration" };
    // Packages from earlier versions of this tool integrated themselves with their own
    // integrate.sh; the old copy takes that out before bread-menu takes over.
    let preinst = format!("#!/bin/sh\n{guard}{}if [ -x {dir}/integrate.sh ]; then {dir}/integrate.sh remove; fi\n", target_guard(config));
    // bread-menu brings the menu row, launcher and D-Bus policy in line with the registry; an
    // upgrade then restarts the app, so the new copy replaces the running one.
    let postinst = format!(r#"#!/bin/sh
{guard}status=0
/bin/sh {BREAD_MENU} sync --require {service} || status=$?
case "$status" in
    0) ;;
    3) echo '{app}: the root filesystem is read-only; the {what} is added at the next boot.' >&2 ;;
    *) echo "{app}: menu registration failed (bread-menu exit $status)." >&2; exit 1 ;;
esac
{init} restart
"#);
    let conf = registry_path(config);
    let prerm = format!(r#"#!/bin/sh
{guard}case "${{1:-}}" in upgrade) exit 0 ;; esac
{init} stop
conf={conf}
if [ -e "$conf" ] || [ -L "$conf" ]; then mv -f "$conf" "$conf.removing"; fi
status=0
/bin/sh {BREAD_MENU} sync --require {service} || status=$?
case "$status" in
    0|3)
        rm -f "$conf.removing"
        [ "$status" = 0 ] || echo '{app}: the root filesystem is read-only; the {what} is removed at the next boot.' >&2 ;;
    *)
        if [ -e "$conf.removing" ] || [ -L "$conf.removing" ]; then mv -f "$conf.removing" "$conf"; fi
        echo "{app}: menu removal failed (bread-menu exit $status)." >&2
        exit 1 ;;
esac
"#);
    let mut files = Files::new();
    files.insert("control".into(), (control.into_bytes(), 0o644));
    for (name, script) in [("preinst", preinst), ("postinst", postinst), ("prerm", prerm)] {
        files.insert(name.into(), (script.into_bytes(), 0o755));
    }
    files
}

/// Install only on the package's firmware, as breadpkg's guard does: `readEeprom -m` and
/// /etc/sw-versions against the targets' `model/product/version` patterns.
fn target_guard(config: &Config) -> String {
    let chosen: Vec<_> = TARGETS.iter().filter(|t| config.targets.iter().any(|n| n == t.0)).collect();
    let patterns: Vec<&str> = chosen.iter().map(|t| t.2).collect();
    let supported: Vec<&str> = chosen.iter().map(|t| t.1).collect();
    format!(r#"model=$(/usr/sbin/readEeprom -m 2>/dev/null) || model=
product= version=
if [ -r /etc/sw-versions ]; then
    read -r product version _ </etc/sw-versions || :
fi
case "$model/$product/$version" in
    {}) ;;
    *) echo '{} supports only: {}.' >&2; exit 1 ;;
esac
"#, patterns.join("|"), config.app, supported.join("; "))
}

/// The registry entry bread-menuext and bread-menu read.
fn registry_path(config: &Config) -> String { format!("/opt/etc/bread-menu/apps.d/{}.conf", config.app) }

fn registry(config: &Config) -> String {
    let mut text = format!("app_id={}\n", config.app_id);
    if let Some(id) = config.id { text += &format!("id={id}\n"); }
    text += &format!("name={}\nexec={}/launch\n", config.name, config.dir());
    if config.menu { text += &format!("menu={}\n", config.name); }
    text += &format!("service={}\n", config.service);
    if !config.extensions.is_empty() {
        text += &format!("extensions={}\n", config.extensions.join("|"));
        if config.extensions_override { text += "extensions_mode=override\n"; }
    }
    text
}

/// Starts the app with the name and D-Bus name it reads with `Options::from_env`. Baker and
/// bread-menu's launcher pass the activity in `BREAD_ACTIVITY`; a fixed one is the default for
/// the init script.
fn launch(config: &Config) -> String {
    let args: String = config.args.iter().map(|a| format!(" {a}")).collect();
    let activity = match config.id {
        Some(id) => format!("BREAD_ACTIVITY=${{BREAD_ACTIVITY:-{id}}}\nexport BREAD_ACTIVITY\n"),
        None => String::new(),
    };
    format!("#!/bin/sh\n# {app}: run by the menu, bread-menu's launcher and its init script.\n\
        BREAD_APP_NAME='{name}'\nBREAD_SERVICE={service}\nexport BREAD_APP_NAME BREAD_SERVICE\n{activity}\
        exec /opt/bin/bread-app-run {dir}/{program}{args} \"$@\"\n",
        app = config.app, name = config.name, service = config.bus_name(), dir = config.dir(), program = config.program)
}

fn init_name(config: &Config) -> String { format!("S81{}", config.app) }

/// Entware's boot hook: starts a daemon app at boot, and stops the app for an upgrade or removal.
fn init(config: &Config) -> String {
    let (dir, program, app) = (config.dir(), &config.program, &config.app);
    let log = format!(">/tmp/{app}.log 2>&1 &");
    let start = match (config.daemon, config.id) {
        (false, _) => ":".into(),   // started from the menu
        (true, Some(_)) => format!("{dir}/launch {log}"),
        // Only bread-menu's launcher knows an allocated activity (S61bread-menuext syncs first).
        (true, None) => format!("if [ -x {l} ]; then {l} {log} else echo '{app}: not registered yet; see bread-menu status' >&2; fi",
            l = config.launcher()),
    };
    format!(r#"#!/bin/sh
# Entware boot hook. Offline package roots never execute this hook.
set -eu
PATH=/opt/bin:/opt/sbin:/usr/sbin:/usr/bin:/sbin:/bin
case "${{1:-start}}" in
    start) {start} ;;
    stop)
        # Wait for the app to exit so package removal never deletes its files under it.
        start-stop-daemon -K -q -x {dir}/{program} || :
        for second in 1 2 3 4 5; do start-stop-daemon -K -t -q -x {dir}/{program} || break; sleep 1; done ;;
    restart) "$0" stop; "$0" start ;;
    *) echo 'Usage: {init} {{start|stop|restart}}' >&2; exit 2 ;;
esac
"#, init = init_name(config))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};

    pub fn config() -> Config {
        Config { app: "notes".into(), app_id: "com.example.notes".into(), name: "notes (beta)".into(), menu: true, id: None,
            service: "notes".into(), extensions: vec![".md".into(), ".org".into()], extensions_override: false,
            args: vec!["--daemon".into()], daemon: true, version: "0.2.0-1".into(), description: "Notes".into(),
            maintainer: "A B".into(), license: Some("MIT".into()),
            depends: vec!["bread-app-runtime (>= 0.3-4)".into(), "bread-menuext (>= 0.3-1)".into()],
            targets: vec!["nls-ereader-3.1.0".into(), "braille-reader-2.6.0".into()],
            program: "notes".into(), files: vec![], checked_simd: vec![] }
    }

    fn text(files: &Files, name: &str) -> String { String::from_utf8(files[name].0.clone()).unwrap() }

    #[test]
    fn the_registry_entry_and_launcher() {
        assert_eq!(registry(&config()), "app_id=com.example.notes\nname=notes (beta)\nexec=/opt/lib/notes/launch\n\
            menu=notes (beta)\nservice=notes\nextensions=.md|.org\n");
        let mut fixed = config();
        (fixed.id, fixed.menu, fixed.extensions) = (Some(2100), false, vec![]);
        assert_eq!(registry(&fixed), "app_id=com.example.notes\nid=2100\nname=notes (beta)\nexec=/opt/lib/notes/launch\nservice=notes\n");

        let text = launch(&config());
        assert!(text.contains("BREAD_APP_NAME='notes (beta)'\nBREAD_SERVICE=com.humanware.app.notes\nexport BREAD_APP_NAME BREAD_SERVICE\nexec"));
        assert!(text.ends_with("exec /opt/bin/bread-app-run /opt/lib/notes/notes --daemon \"$@\"\n"));
        assert!(launch(&fixed).contains("BREAD_ACTIVITY=${BREAD_ACTIVITY:-2100}\nexport BREAD_ACTIVITY\n"));
        let files = data(&config(), b"elf".to_vec(), vec![]);
        assert_eq!(files["opt/etc/bread-menu/apps.d/notes.conf"].1, 0o644);
    }

    #[test]
    fn the_init_script_starts_through_the_launcher_that_knows_the_activity() {
        assert!(init(&config()).contains("start) if [ -x /usr/bin/bread-notes ]; then /usr/bin/bread-notes >/tmp/notes.log 2>&1 & else"));
        let mut fixed = config();
        fixed.id = Some(2100);
        assert!(init(&fixed).contains("start) /opt/lib/notes/launch >/tmp/notes.log 2>&1 & ;;"));
        fixed.daemon = false;
        assert!(!init(&fixed).contains("launch"));
        for c in [config(), fixed] {
            let out = Command::new("sh").args(["-n", "-c", &init(&c)]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        }
    }

    #[test]
    fn the_control_file_and_scripts() {
        let c = control(&config(), 10);
        let control = text(&c, "control");
        assert!(control.contains("Depends: bread-app-runtime (>= 0.3-4), bread-menuext (>= 0.3-1)\nLicense: MIT\n"));
        assert!(control.contains("Bread-Targets: nls-ereader-3.1.0 braille-reader-2.6.0\n"));
        assert!(text(&c, "preinst").ends_with("if [ -x /opt/lib/notes/integrate.sh ]; then /opt/lib/notes/integrate.sh remove; fi\n"));
        assert!(text(&c, "postinst").contains("/bin/sh /opt/lib/bread-menuext/bread-menu sync --require notes || status=$?\n"));
        assert!(text(&c, "postinst").ends_with("/opt/etc/init.d/S81notes restart\n"));
        assert!(text(&c, "prerm").contains("upgrade) exit 0 ;; esac\n/opt/etc/init.d/S81notes stop\nconf=/opt/etc/bread-menu/apps.d/notes.conf\n"));
        for name in ["preinst", "postinst", "prerm"] {
            assert!(text(&c, name).starts_with("#!/bin/sh\nset -eu\n[ -z \"${IPKG_INSTROOT:-${OPKG_INSTROOT:-}}\" ] || exit 0\n"));
            let out = Command::new("sh").args(["-n", "-c", &text(&c, name)]).output().unwrap();
            assert!(out.status.success(), "{name}: {}", String::from_utf8_lossy(&out.stderr));
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cargo-bread-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_guard_accepts_only_the_targets() {
        let dir = scratch("guard");
        let guard = |model: &str, firmware: &str| -> Output {
            std::fs::write(dir.join("readEeprom"), format!("#!/bin/sh\necho {model}\n")).unwrap();
            Command::new("chmod").arg("+x").arg(dir.join("readEeprom")).status().unwrap();
            std::fs::write(dir.join("sw-versions"), format!("{firmware}\n")).unwrap();
            let script = target_guard(&config()).replace("/usr/sbin/readEeprom", dir.join("readEeprom").to_str().unwrap())
                .replace("/etc/sw-versions", dir.join("sw-versions").to_str().unwrap());
            Command::new("sh").args(["-eu", "-c", &script]).output().unwrap()
        };
        assert!(guard("_NLSBR20", "NLS_eReader 3.1.0_build4432").status.success());
        assert!(guard("_APHQT40", "Braille_Reader 2.6.0_build5120").status.success());
        let refused = guard("_NLSBR20", "NLS_eReader 3.0.1_build3486");
        assert!(!refused.status.success());
        assert!(String::from_utf8_lossy(&refused.stderr).starts_with("notes supports only: HumanWare/APH Braille Reader"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// bread-sdk's bread-menu, from BREAD_SDK or a checkout beside this repository.
    fn bread_menu() -> Option<PathBuf> {
        let sdk = std::env::var_os("BREAD_SDK").map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bread-sdk"));
        Some(sdk.join("menuext/package/bread-menu")).filter(|p| p.exists())
    }

    /// The registry entry through bread-menu on a fake reader root, as bread-sdk's tests run it.
    #[test]
    fn bread_menu_registers_and_removes_the_app() {
        let Some(script) = bread_menu() else { eprintln!("skipped: no bread-sdk checkout (set BREAD_SDK)"); return };
        let root = scratch("root");
        for dir in ["usr/bin", "usr/sbin", "etc/init.d", "mnt/profile/userprofile", "mnt/profile/appsConfigs",
                    "opt/lib/bread-menuext", "opt/etc/bread-menu/apps.d", "proc"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("opt/lib/bread-menuext/bread-menuext.so"), "").unwrap();
        std::fs::write(root.join("etc/init.d/S61bread-menuext"), "").unwrap();
        std::fs::write(root.join("etc/sw-versions"), "Braille_Reader 2.6.0_build5120\n").unwrap();
        std::fs::write(root.join("etc/ssh-unlock-model"), "_APHQT40\n").unwrap();
        std::fs::write(root.join("proc/mounts"), "/dev/root / ext4 rw,relatime 0 0\n").unwrap();
        let menu = "<version>0.60</version>\n<appmenu>\n<product id=\"_APHQT40\">\n<app id=\"com.humanware.clock\"/>\n</product>\n</appmenu>\n";
        for m in ["appmenu.xml", "userprofile/appmenu.xml"] { std::fs::write(root.join("mnt/profile").join(m), menu).unwrap(); }
        let conf = root.join("opt/etc/bread-menu/apps.d/notes.conf");
        std::fs::write(&conf, registry(&config())).unwrap();
        Command::new("chmod").args(["644"]).arg(&conf).status().unwrap();
        let run = |args: &[&str]| {
            let out = Command::new("sh").arg(&script).args(args).arg("--root").arg(&root).env_remove("BREAD_MENU_MOUNTS").output().unwrap();
            assert!(out.status.success(), "{args:?}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        };
        let check = Command::new("sh").arg(&script).arg("check").arg(&conf).output().unwrap();
        assert!(check.status.success(), "{}", String::from_utf8_lossy(&check.stderr));

        run(&["sync", "--require", "notes"]);
        let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
        assert_eq!(read("opt/var/lib/bread-menu/ids"), "2000 com.example.notes\n");
        assert_eq!(read("usr/bin/bread-notes"), "#!/bin/sh\nexport BREAD_ACTIVITY=2000\nexec /opt/lib/notes/launch\n");
        assert_eq!(config().launcher(), "/usr/bin/bread-notes");
        assert!(read("etc/dbus-1/system.d/notes.conf").contains("<allow own=\"com.humanware.app.notes\"/>"));
        let installed = read("mnt/profile/appmenu.xml");
        assert!(installed.contains("<app id=\"com.example.notes\" xml=\"notes.xml\" name=\"notes (beta)\""), "{installed}");

        // What prerm does on removal.
        std::fs::rename(&conf, root.join("opt/etc/bread-menu/apps.d/notes.conf.removing")).unwrap();
        run(&["sync", "--require", "notes"]);
        assert_eq!(read("mnt/profile/appmenu.xml"), menu);
        assert!(!root.join("usr/bin/bread-notes").exists() && !root.join("etc/dbus-1/system.d/notes.conf").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
