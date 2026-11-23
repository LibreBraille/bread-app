//! What goes in the package besides the program: its launcher, its menu integration, its init
//! script and opkg's scripts, laid out as Cellshock's own apps are.
use crate::config::Config;
use crate::ipk::Files;

const INTEGRATE: &str = include_str!("../templates/integrate.sh");

/// The program's file, the app's own files and the package's scripts, by path on the reader.
pub fn data(config: &Config, program: Vec<u8>, extra: Vec<(String, Vec<u8>, u32)>) -> Files {
    let dir = config.dir();
    let rel = &dir[1..];
    let mut files = Files::new();
    files.insert(format!("{rel}/{}", config.program), (program, 0o755));
    files.insert(format!("{rel}/launch"), (launch(config).into_bytes(), 0o755));
    files.insert(format!("{rel}/integrate.sh"), (integrate(config).into_bytes(), 0o755));
    files.insert(format!("opt/etc/init.d/{}", init_name(config)), (init(config).into_bytes(), 0o755));
    for (to, data, mode) in extra { files.insert(format!("{rel}/{to}"), (data, mode)); }
    files
}

/// opkg's control file and scripts.
pub fn control(config: &Config, installed_size: usize) -> Files {
    let control = format!("Package: {}\nVersion: {}\nArchitecture: armv7-3.2\nSection: utils\nPriority: optional\n\
        Maintainer: {}\nDepends: {}\nReboot-Required: yes\nDescription: {}\nInstalled-Size: {installed_size}\n",
        config.app, config.version, config.maintainer, config.depends.join(", "), config.description);
    let (dir, init) = (config.dir(), format!("/opt/etc/init.d/{}", init_name(config)));
    let guard = "set -eu\n[ -z \"${IPKG_INSTROOT:-${OPKG_INSTROOT:-}}\" ] || exit 0\n";
    // An upgrade removes the old integration (preinst, with the old package's script), installs
    // the new one and restarts the app, so the new copy replaces the running one.
    let preinst = format!("#!/bin/sh\n{guard}if [ -x {dir}/integrate.sh ]; then {dir}/integrate.sh remove; fi\n");
    let postinst = format!("#!/bin/sh\n{guard}{dir}/integrate.sh install\n{init} restart\n");
    let prerm = format!("#!/bin/sh\n{guard}case \"${{1:-}}\" in upgrade) exit 0 ;; esac\n{init} stop\n{dir}/integrate.sh remove\n");
    let mut files = Files::new();
    files.insert("control".into(), (control.into_bytes(), 0o644));
    for (name, script) in [("preinst", preinst), ("postinst", postinst), ("prerm", prerm)] {
        files.insert(name.into(), (script.into_bytes(), 0o755));
    }
    files
}

/// Starts the app as its menu row does, with the name, D-Bus name and activity it reads with
/// `Options::from_env`.
fn launch(config: &Config) -> String {
    let args: String = config.args.iter().map(|a| format!(" {a}")).collect();
    format!("#!/bin/sh\n# {name}: run by its menu row and its init script.\n\
        BREAD_APP_NAME='{name}'\nBREAD_SERVICE={service}\nBREAD_ACTIVITY={id}\n\
        export BREAD_APP_NAME BREAD_SERVICE BREAD_ACTIVITY\n\
        exec /opt/bin/bread-app-run {dir}/{program}{args} \"$@\"\n",
        name = config.name, service = config.service, id = config.id, dir = config.dir(), program = config.program)
}

fn init_name(config: &Config) -> String { format!("S81{}", config.app) }

/// Entware's boot hook: starts a daemon app at boot, and stops the app for an upgrade or removal.
fn init(config: &Config) -> String {
    let (dir, program, app) = (config.dir(), &config.program, &config.app);
    let start = if config.daemon { format!("{dir}/launch >/tmp/{app}.log 2>&1 &") } else { ":   # started from its menu row".into() };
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

/// Cellshock's menu integration with this app's names (see `templates/integrate.sh`).
fn integrate(config: &Config) -> String {
    INTEGRATE.replace("@LAUNCHER@", &config.launcher())
        .replace("@XML@", &format!("{}.xml", config.app.replace('-', "_")))
        .replace("@EXEC@", &format!("{}/launch", config.dir()))
        .replace("@SERVICE@", &config.service)
        .replace("@NAME@", &config.name)
        .replace("@ID@", &config.id.to_string())
        .replace("@APP@", &config.app)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    pub fn config() -> Config {
        Config { app: "notes".into(), name: "notes (beta)".into(), id: 1100, service: "com.humanware.app.notes".into(),
            args: vec!["--daemon".into()], daemon: true, version: "0.2.0-1".into(), description: "Notes".into(),
            maintainer: "A B".into(), depends: vec!["bread-app-runtime (>= 0.3-1)".into(), "bread-menuext (>= 0.1-3)".into()],
            program: "notes".into(), files: vec![], checked_simd: vec![] }
    }

    #[test]
    fn every_placeholder_is_filled() {
        let script = integrate(&config());
        assert!(!script.contains('@'), "{}", script.lines().filter(|l| l.contains('@')).collect::<Vec<_>>().join("\n"));
        assert!(script.contains("exec /opt/lib/notes/launch\n"));
        assert!(script.contains(r#"printf 'id=1100\napp_id=%s\nname=notes (beta)\nexec=/opt/lib/notes/launch\n'"#));
    }

    #[test]
    fn the_launcher_gives_the_app_its_names() {
        let text = launch(&config());
        assert!(text.contains("BREAD_APP_NAME='notes (beta)'\nBREAD_SERVICE=com.humanware.app.notes\nBREAD_ACTIVITY=1100\n"));
        assert!(text.ends_with("exec /opt/bin/bread-app-run /opt/lib/notes/notes --daemon \"$@\"\n"));
    }

    #[test]
    fn an_upgrade_restarts_and_a_removal_stops_first() {
        let c = control(&config(), 10);
        let text = |n: &str| String::from_utf8(c[n].0.clone()).unwrap();
        assert!(text("postinst").ends_with("/opt/lib/notes/integrate.sh install\n/opt/etc/init.d/S81notes restart\n"));
        assert!(text("prerm").ends_with("upgrade) exit 0 ;; esac\n/opt/etc/init.d/S81notes stop\n/opt/lib/notes/integrate.sh remove\n"));
        assert!(text("control").contains("Depends: bread-app-runtime (>= 0.3-1), bread-menuext (>= 0.1-3)\n"));
        let mut quiet = config();
        quiet.daemon = false;
        assert!(!init(&quiet).contains("launch"));
        assert!(init(&config()).contains("start) /opt/lib/notes/launch >/tmp/notes.log 2>&1 & ;;"));
    }

    fn sh(script: &Path, args: &[&str]) -> std::process::Output {
        Command::new("sh").arg(script).args(args).output().unwrap()
    }

    /// The generated integration on a fake reader root, as Cellshock's tests run its apps'.
    #[test]
    fn integration_installs_and_removes_on_a_fake_reader() {
        let root = std::env::temp_dir().join(format!("cargo-bread-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["usr/bin", "usr/sbin", "etc/init.d", "mnt/profile/userprofile", "mnt/profile/appsConfigs", "opt/lib/bread-menuext"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("opt/lib/bread-menuext/bread-menuext.so"), "").unwrap();
        std::fs::write(root.join("etc/init.d/S61bread-menuext"), "").unwrap();
        std::fs::write(root.join("etc/sw-versions"), "Braille_Reader 2.6.0_build5120\n").unwrap();
        std::fs::write(root.join("etc/ssh-unlock-model"), "_APHQT40\n").unwrap();
        let menu = "<version>0.60</version>\n<appmenu>\n<product id=\"_APHQT40\">\n<app id=\"com.humanware.clock\"/>\n</product>\n</appmenu>\n";
        for m in ["appmenu.xml", "userprofile/appmenu.xml"] { std::fs::write(root.join("mnt/profile").join(m), menu).unwrap(); }
        let script = root.join("integrate.sh");
        std::fs::write(&script, integrate(&config())).unwrap();
        let r = root.to_str().unwrap();

        let out = sh(&script, &["install", r]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
        assert_eq!(read("opt/etc/bread-menu/apps.d/notes.conf"),
                   "id=1100\napp_id=org.bread.menutest.1100\nname=notes (beta)\nexec=/opt/lib/notes/launch\n");
        assert_eq!(read("usr/bin/bread-notes"), "#!/bin/sh\nexec /opt/lib/notes/launch\n");
        assert!(read("etc/dbus-1/system.d/notes.conf").contains("<allow own=\"com.humanware.app.notes\"/>"));
        assert!(read("mnt/profile/appsConfigs/notes.xml").contains("<exec>bread-notes</exec>"));
        let installed = read("mnt/profile/appmenu.xml");
        assert!(installed.contains("<app id=\"org.bread.menutest.1100\" xml=\"notes.xml\" name=\"notes (beta)\""), "{installed}");
        assert!(installed.find("menutest.1100") < installed.find("com.humanware.clock"));

        // A second app may not take the same activity.
        let mut other = config();
        other.app = "other".into();
        let other_script = root.join("other.sh");
        std::fs::write(&other_script, integrate(&other)).unwrap();
        let out = sh(&other_script, &["install", r]);
        assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("1100 is occupied"));

        let out = sh(&script, &["remove", r]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(read("mnt/profile/appmenu.xml"), menu);
        assert!(!root.join("opt/etc/bread-menu/apps.d/notes.conf").exists() && !root.join("usr/bin/bread-notes").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
