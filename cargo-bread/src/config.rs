//! What a package is made from: `[package.metadata.bread]` in the app's `Cargo.toml`, checked
//! against what bread-menuext, the firmware's menu and the runtime accept.
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Activities 1000-1999 are reserved for system apps (Cellshock's and the NLS editors').
const SYSTEM_IDS: std::ops::RangeInclusive<u32> = 1000..=1999;
/// Activity 0 and a registry entry without `id` need runtime 0.3-4 and bread-menuext 0.3-1.
const DEPENDS: [&str; 2] = ["bread-app-runtime (>= 0.3-5)", "bread-menuext (>= 0.3-1)"];

/// The firmware a package installs on, by Openbread's target names (breadpkg's targets.json):
/// `model/product/version` patterns as `readEeprom -m` and /etc/sw-versions give them.
pub const TARGETS: [(&str, &str, &str); 3] = [
    ("braille-reader-2.6.0", "HumanWare/APH Braille Reader 2.6.0 build 5120", "*/Braille_Reader/2.6.0_build5120"),
    ("nls-ereader-3.0.1", "NLS eReader running NLS eReader 3.0.1 build 3486", "_NLSBR20/NLS_eReader/3.0.1_build3486"),
    ("nls-ereader-3.1.0", "NLS eReader running NLS eReader 3.1.0 build 4432", "_NLSBR20/NLS_eReader/3.1.0_build4432"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// The package's name on the reader: its files in /opt/lib/APP and its registry entry.
    pub app: String,
    /// The registry's `app_id`: the app's name in the firmware's menu and configuration.
    pub app_id: String,
    /// Baker's name for the activity, and the menu row's label.
    pub name: String,
    /// Whether the app has a menu row.
    pub menu: bool,
    /// A fixed activity; `None` lets bread-menu allocate one from 2000 up.
    pub id: Option<u32>,
    /// The registry's `service`: the app owns the D-Bus name `com.humanware.app.SERVICE`.
    pub service: String,
    /// File types the file manager opens in the app, and whether it takes them from stock apps.
    pub extensions: Vec<String>,
    pub extensions_override: bool,
    /// Fixed arguments the launcher passes.
    pub args: Vec<String>,
    /// Started at boot by its init script, as Cellshock's apps are, rather than only from the menu.
    pub daemon: bool,
    /// opkg's version: the crate's, then `-` and the revision.
    pub version: String,
    pub description: String,
    pub maintainer: String,
    pub license: Option<String>,
    pub depends: Vec<String>,
    /// Names from [`TARGETS`].
    pub targets: Vec<String>,
    /// The program's file name in /opt/lib/APP.
    pub program: String,
    /// Extra files: their path in /opt/lib/APP, and where they come from.
    pub files: Vec<(String, PathBuf)>,
    /// Functions that use NEON or d16-d31 only after checking the CPU has them, as ring's do
    /// (symbol names, `*` matching anything).
    pub checked_simd: Vec<String>,
}

/// Which of the package's targets to build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target { Bin(Option<String>), Example(String) }

impl Config {
    /// From `cargo metadata`'s entry for the package.
    pub fn from_package(package: &Value, target: &Target, revision: Option<u32>) -> Result<Config, String> {
        let crate_name = string(package, "name").ok_or("the package has no name")?;
        let dir = package["manifest_path"].as_str().map(Path::new).and_then(Path::parent).ok_or("no manifest path")?;
        let bread = &package["metadata"]["bread"];
        let (meta, program, default_app) = match target {
            Target::Example(example) => {
                let meta = &bread["examples"][example];
                if meta.is_null() { return Err(format!("no [package.metadata.bread.examples.{example}] in Cargo.toml")); }
                if !has_target(package, "example", example) { return Err(format!("no example {example}")); }
                (meta, example.clone(), format!("{crate_name}-{example}"))
            }
            Target::Bin(bin) => {
                if bread.is_null() || bread.get("app-id").is_none() { return Err("no [package.metadata.bread] with an app-id in Cargo.toml".into()); }
                let bins: Vec<&str> = targets(package, "bin");
                let program = match bin {
                    Some(bin) if bins.contains(&bin.as_str()) => bin.clone(),
                    Some(bin) => return Err(format!("no binary {bin}")),
                    None if bins.len() == 1 => bins[0].to_string(),
                    None if bins.is_empty() => return Err("the package has no binary; pass --example".into()),
                    None => return Err(format!("the package has several binaries ({}); pass --bin", bins.join(", "))),
                };
                (bread, program, crate_name.to_string())
            }
        };
        known_keys(meta, &["app", "app-id", "name", "menu", "id", "service", "extensions", "extensions-mode", "args", "daemon",
            "revision", "description", "maintainer", "license", "depends", "targets", "files", "checked-simd", "examples"])?;
        let app = string(meta, "app").unwrap_or(&default_app).to_string();
        let app_id = string(meta, "app-id").ok_or("`app-id` (a reverse-DNS name of your own, such as com.example.notes) is required")?.to_string();
        let name = string(meta, "name").ok_or("`name` (the menu row) is required")?.to_string();
        let menu = boolean(meta, "menu", true)?;
        let id = match &meta["id"] {
            Value::Null => None,
            v => Some(v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or("`id` is a number; leave it out to have one allocated")?),
        };
        // The registry's short name; the full D-Bus name is accepted too.
        let service = match string(meta, "service") {
            Some(s) => s.strip_prefix("com.humanware.app.").unwrap_or(s).to_string(),
            None => app.replace('-', "_"),
        };
        let extensions = strings(meta, "extensions")?;
        let extensions_override = match string(meta, "extensions-mode") {
            None | Some("fallback") => false,
            Some("override") => true,
            Some(m) => return Err(format!("extensions-mode {m:?}: fallback or override")),
        };
        if extensions.is_empty() && meta.get("extensions-mode").is_some() { return Err("`extensions-mode` needs `extensions`".into()); }
        let args = strings(meta, "args")?;
        let daemon = boolean(meta, "daemon", true)?;
        let revision = match revision { Some(r) => r as u64, None => meta["revision"].as_u64().unwrap_or(1) };
        let version = format!("{}-{revision}", string(package, "version").unwrap_or("0.1.0"));
        let description = string(meta, "description").or_else(|| string(package, "description")).unwrap_or(&name).to_string();
        let maintainer = string(meta, "maintainer").map(str::to_string)
            .or_else(|| package["authors"].get(0).and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| "unknown".into());
        let license = string(meta, "license").or_else(|| string(package, "license")).map(str::to_string);
        let mut depends: Vec<String> = DEPENDS.iter().map(|d| d.to_string()).collect();
        depends.extend(strings(meta, "depends")?);
        let mut targets = strings(meta, "targets")?;
        if targets.is_empty() { targets = TARGETS.iter().map(|t| t.0.to_string()).collect(); }
        let checked_simd = strings(meta, "checked-simd")?;
        let mut files = Vec::new();
        match &meta["files"] {
            Value::Null => {}
            Value::Object(map) => for (to, from) in map {
                let from = from.as_str().ok_or("`files` maps a path in /opt/lib/APP to a source file")?;
                files.push((to.clone(), dir.join(from)));
            },
            _ => return Err("`files` is a table".into()),
        }
        let config = Config { app, app_id, name, menu, id, service, extensions, extensions_override, args, daemon, version,
            description, maintainer, license, depends, targets, program, files, checked_simd };
        config.check()?;
        Ok(config)
    }

    /// What the reader accepts. Every field ends up in shell scripts or bread-menu's registry
    /// (which rejects the whole file over one bad value), so each is held to their rules.
    pub fn check(&self) -> Result<(), String> {
        let lower = |s: &str| s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if self.app.is_empty() || self.app.len() > 40 || !lower(&self.app) || !self.app.as_bytes()[0].is_ascii_lowercase() {
            return Err(format!("app {:?}: a to z, digits and -, starting with a letter, at most 40", self.app));
        }
        if self.app.starts_with("bread-menuext") || self.app.starts_with("bread-app-runtime") {
            return Err(format!("app {:?} is Cellshock's", self.app));
        }
        if self.app_id.is_empty() || self.app_id.len() > 96 || self.app_id.starts_with("com.humanware.")
            || !self.app_id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
            return Err(format!("app-id {:?}: 1 to 96 letters, digits and ._-, not starting with com.humanware.", self.app_id));
        }
        if self.name.is_empty() || self.name.len() > 64 || !self.name.bytes().all(|b| b.is_ascii_alphanumeric() || b" ._-+()".contains(&b)) {
            return Err(format!("name {:?}: letters, digits, spaces and ._-+() only, at most 64", self.name));
        }
        if let Some(id) = self.id {
            if !(100..=65535).contains(&id) { return Err(format!("id {id}: 100 to 65535")); }
            if SYSTEM_IDS.contains(&id) { return Err(format!("id {id}: 1000 to 1999 are for system apps; leave id out to have one allocated")); }
        }
        let s = self.service.as_bytes();
        if s.is_empty() || s.len() > 48 || !s[0].is_ascii_lowercase() || !s.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_') {
            return Err(format!("service {:?}: a to z, digits and _, starting with a letter, at most 48", self.service));
        }
        if self.extensions.len() > 32 { return Err("at most 32 extensions".into()); }
        for e in &self.extensions {
            let rest = e.strip_prefix('.').unwrap_or("");
            if rest.is_empty() || rest.len() > 15 || !rest.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_+-".contains(&b)) {
                return Err(format!("extension {e:?}: . then 1 to 15 of a-z0-9_+-"));
            }
        }
        // Without a fixed id, only Baker and bread-menu's launcher (which a menu row gets) know
        // the activity, so the init script starts the app through that launcher.
        if self.daemon && !self.menu && self.id.is_none() {
            return Err("a daemon without a menu row needs an `id`: its init script can't learn an allocated one".into());
        }
        for arg in &self.args {
            // bread-menuext's characters for exec, without its space: one word each.
            if arg.is_empty() || !arg.bytes().all(|b| b.is_ascii_alphanumeric() || b"_./=:+,@%-".contains(&b)) {
                return Err(format!("argument {arg:?}: letters, digits and _./=:+,@%- only"));
            }
        }
        let version = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b".+~-".contains(&b));
        if !version(&self.version) { return Err(format!("version {:?}", self.version)); }
        let control = |s: &str| !s.is_empty() && !s.contains('\n');
        if !control(&self.description) || !control(&self.maintainer) || !self.license.as_deref().map_or(true, control)
            || !self.depends.iter().all(|d| control(d) && !d.contains(',')) {
            return Err("description, maintainer, license and depends are one line each".into());
        }
        if self.targets.is_empty() { return Err("`targets` is empty".into()); }
        for t in &self.targets {
            if !TARGETS.iter().any(|k| k.0 == t) {
                return Err(format!("target {t:?}: one of {}", TARGETS.iter().map(|k| k.0).collect::<Vec<_>>().join(", ")));
            }
        }
        let reserved = ["launch", "integrate.sh", &self.program];
        for (to, _) in &self.files {
            let parts: Vec<&str> = to.split('/').collect();
            if to.starts_with('/') || parts.iter().any(|p| p.is_empty() || *p == "." || *p == "..")
                || !to.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-/+".contains(&b)) {
                return Err(format!("file {to:?}: a relative path in /opt/lib/{} (letters, digits, _.-+)", self.app));
            }
            if reserved.contains(&parts[0]) { return Err(format!("file {to:?} is the package's own")); }
        }
        Ok(())
    }

    /// The D-Bus name the app owns.
    pub fn bus_name(&self) -> String { format!("com.humanware.app.{}", self.service) }
    /// bread-menu's launcher for a menu row, which passes the activity.
    pub fn launcher(&self) -> String { format!("/usr/bin/bread-{}", self.service.replace('_', "-")) }
    /// The app's directory on the reader.
    pub fn dir(&self) -> String { format!("/opt/lib/{}", self.app) }
}

fn string<'a>(v: &'a Value, key: &str) -> Option<&'a str> { v.get(key).and_then(Value::as_str) }
fn strings(v: &Value, key: &str) -> Result<Vec<String>, String> {
    match &v[key] {
        Value::Null => Ok(Vec::new()),
        Value::Array(a) => a.iter().map(|v| v.as_str().map(str::to_string).ok_or(format!("`{key}` is a list of strings"))).collect(),
        _ => Err(format!("`{key}` is a list of strings")),
    }
}
fn boolean(v: &Value, key: &str, default: bool) -> Result<bool, String> {
    match &v[key] { Value::Null => Ok(default), Value::Bool(b) => Ok(*b), _ => Err(format!("`{key}` is true or false")) }
}

fn targets<'a>(package: &'a Value, kind: &str) -> Vec<&'a str> {
    package["targets"].as_array().into_iter().flatten()
        .filter(|t| t["kind"].as_array().is_some_and(|k| k.iter().any(|k| k == kind)))
        .filter_map(|t| t["name"].as_str()).collect()
}
fn has_target(package: &Value, kind: &str, name: &str) -> bool { targets(package, kind).contains(&name) }

fn known_keys(meta: &Value, known: &[&str]) -> Result<(), String> {
    let Some(map) = meta.as_object() else { return Err("[package.metadata.bread] is a table".into()) };
    match map.keys().find(|k| !known.contains(&k.as_str())) {
        Some(k) => Err(format!("unknown key `{k}` in the bread metadata")),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn package(bread: Value) -> Value {
        json!({ "name": "notes", "version": "0.2.0", "manifest_path": "/src/notes/Cargo.toml", "authors": ["A B <a@b>"], "license": "MIT",
            "targets": [{ "name": "notes", "kind": ["bin"] }, { "name": "demo", "kind": ["example"] }],
            "metadata": { "bread": bread } })
    }

    #[test]
    fn defaults_come_from_the_crate() {
        let c = Config::from_package(&package(json!({ "app-id": "com.example.notes", "name": "notes" })), &Target::Bin(None), None).unwrap();
        assert_eq!((c.app.as_str(), c.service.as_str(), c.version.as_str(), c.program.as_str()), ("notes", "notes", "0.2.0-1", "notes"));
        assert_eq!((c.daemon, c.menu, c.id, c.maintainer.as_str(), c.description.as_str()), (true, true, None, "A B <a@b>", "notes"));
        assert_eq!((c.license.as_deref(), c.targets.len()), (Some("MIT"), 3));
        assert_eq!(c.depends, DEPENDS);
        assert_eq!((c.bus_name().as_str(), c.launcher().as_str()), ("com.humanware.app.notes", "/usr/bin/bread-notes"));
    }

    #[test]
    fn an_example_has_its_own_table() {
        let p = package(json!({ "examples": { "demo": { "app-id": "com.example.notes.demo", "id": 2100, "name": "notes demo",
            "args": ["--daemon"], "revision": 3, "service": "com.humanware.app.demo", "extensions": [".md", ".org"],
            "extensions-mode": "override", "targets": ["nls-ereader-3.1.0"], "files": { "help/en.txt": "assets/en.txt" } } } }));
        let c = Config::from_package(&p, &Target::Example("demo".into()), None).unwrap();
        assert_eq!((c.app.as_str(), c.service.as_str(), c.version.as_str(), c.id), ("notes-demo", "demo", "0.2.0-3", Some(2100)));
        assert_eq!((c.args.as_slice(), c.extensions.as_slice(), c.extensions_override), (&["--daemon".to_string()][..], &[".md".to_string(), ".org".to_string()][..], true));
        assert_eq!(c.targets, ["nls-ereader-3.1.0"]);
        assert_eq!(c.files, [("help/en.txt".to_string(), PathBuf::from("/src/notes/assets/en.txt"))]);
        assert_eq!(Config::from_package(&p, &Target::Example("demo".into()), Some(7)).unwrap().version, "0.2.0-7");
        assert!(Config::from_package(&p, &Target::Example("other".into()), None).is_err());
    }

    #[test]
    fn what_the_reader_refuses_is_refused() {
        let ok = json!({ "app-id": "com.example.notes", "name": "notes" });
        assert!(Config::from_package(&package(ok.clone()), &Target::Bin(None), None).is_ok());
        for (key, value) in [
            ("app-id", json!(null)),
            ("app-id", json!("com.humanware.notes")),
            ("app-id", json!("com.example/notes")),
            ("name", json!(null)),
            ("name", json!("notes\"/>")),
            ("name", json!("notes $(reboot)")),
            ("id", json!(99)),
            ("id", json!(1004)),
            ("id", json!("2000")),
            ("app", json!("Notes")),
            ("app", json!("bread-menuext")),
            ("service", json!("org.example.notes")),
            ("service", json!("com.humanware.app.1notes")),
            ("service", json!("my-notes")),
            ("extensions", json!(["md"])),
            ("extensions", json!([".MD"])),
            ("extensions-mode", json!("override")),
            ("menu", json!(false)),
            ("targets", json!(["nls-ereader-9"])),
            ("args", json!(["a b"])),
            ("args", json!(["$HOME"])),
            ("files", json!({ "../x": "x" })),
            ("files", json!({ "launch": "x" })),
            ("depends", json!(["a, b"])),
            ("colour", json!("red")),
        ] {
            let mut bad = ok.clone();
            bad[key] = value.clone();
            if value.is_null() { bad.as_object_mut().unwrap().remove(key); }
            assert!(Config::from_package(&package(bad.clone()), &Target::Bin(None), None).is_err(), "{bad}");
        }
        // Without a menu row, a fixed id lets the init script start it; so does not being a daemon.
        for good in [json!({ "menu": false, "id": 2100 }), json!({ "menu": false, "daemon": false })] {
            let mut meta = ok.clone();
            for (k, v) in good.as_object().unwrap() { meta[k] = v.clone(); }
            assert!(Config::from_package(&package(meta.clone()), &Target::Bin(None), None).is_ok(), "{meta}");
        }
    }
}
