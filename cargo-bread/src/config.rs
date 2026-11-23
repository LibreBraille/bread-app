//! What a package is made from: `[package.metadata.bread]` in the app's `Cargo.toml`, checked
//! against what bread-menuext, the firmware's menu and the runtime accept.
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The activities Cellshock's own apps hold.
const RESERVED: [(u32, &str); 2] = [(1001, "Package Manager"), (1004, "Braille Shell")];
const DEPENDS: [&str; 2] = ["bread-app-runtime (>= 0.3-1)", "bread-menuext (>= 0.1-3)"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// The package's name on the reader: its files in /opt/lib/APP, its state, its policy.
    pub app: String,
    /// The menu row.
    pub name: String,
    /// The menu activity.
    pub id: u32,
    /// The D-Bus name the app owns.
    pub service: String,
    /// Fixed arguments the launcher passes.
    pub args: Vec<String>,
    /// Started at boot by its init script, as Cellshock's apps are, rather than only from the menu.
    pub daemon: bool,
    /// opkg's version: the crate's, then `-` and the revision.
    pub version: String,
    pub description: String,
    pub maintainer: String,
    pub depends: Vec<String>,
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
                if bread.is_null() || bread.get("id").is_none() { return Err("no [package.metadata.bread] with an id in Cargo.toml".into()); }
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
        known_keys(meta, &["app", "name", "id", "service", "args", "daemon", "revision", "description", "maintainer", "depends", "files", "checked-simd", "examples"])?;
        let app = string(meta, "app").unwrap_or(&default_app).to_string();
        let name = string(meta, "name").ok_or("`name` (the menu row) is required")?.to_string();
        let id = meta["id"].as_u64().ok_or("`id` (the menu activity) is required: a number")?;
        let service = string(meta, "service").map(str::to_string)
            .unwrap_or_else(|| format!("com.humanware.app.{}", app.replace('-', "_")));
        let args = match &meta["args"] {
            Value::Null => Vec::new(),
            Value::Array(a) => a.iter().map(|v| v.as_str().map(str::to_string).ok_or("`args` are strings")).collect::<Result<_, _>>()?,
            _ => return Err("`args` is a list of strings".into()),
        };
        let daemon = match &meta["daemon"] { Value::Null => true, Value::Bool(b) => *b, _ => return Err("`daemon` is true or false".into()) };
        let revision = match revision { Some(r) => r as u64, None => meta["revision"].as_u64().unwrap_or(1) };
        let version = format!("{}-{revision}", string(package, "version").unwrap_or("0.1.0"));
        let description = string(meta, "description").or_else(|| string(package, "description")).unwrap_or(&name).to_string();
        let maintainer = string(meta, "maintainer").map(str::to_string)
            .or_else(|| package["authors"].get(0).and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| "unknown".into());
        let mut depends: Vec<String> = DEPENDS.iter().map(|d| d.to_string()).collect();
        match &meta["depends"] {
            Value::Null => {}
            Value::Array(a) => for d in a { depends.push(d.as_str().ok_or("`depends` are strings")?.to_string()); },
            _ => return Err("`depends` is a list of strings".into()),
        }
        let checked_simd = match &meta["checked-simd"] {
            Value::Null => Vec::new(),
            Value::Array(a) => a.iter().map(|v| v.as_str().map(str::to_string).ok_or("`checked-simd` are strings")).collect::<Result<_, _>>()?,
            _ => return Err("`checked-simd` is a list of symbol names".into()),
        };
        let mut files = Vec::new();
        match &meta["files"] {
            Value::Null => {}
            Value::Object(map) => for (to, from) in map {
                let from = from.as_str().ok_or("`files` maps a path in /opt/lib/APP to a source file")?;
                files.push((to.clone(), dir.join(from)));
            },
            _ => return Err("`files` is a table".into()),
        }
        let config = Config { app, name, id: u32::try_from(id).unwrap_or(0), service, args, daemon, version, description,
            maintainer, depends, program, files, checked_simd };
        config.check()?;
        Ok(config)
    }

    /// What the reader accepts. Every field ends up in shell scripts, the menu's XML or
    /// bread-menuext's registry, so each is held to the strictest of them.
    pub fn check(&self) -> Result<(), String> {
        let lower = |s: &str| s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if self.app.is_empty() || self.app.len() > 40 || !lower(&self.app) || !self.app.as_bytes()[0].is_ascii_lowercase() {
            return Err(format!("app {:?}: a to z, digits and -, starting with a letter, at most 40", self.app));
        }
        if self.app.starts_with("bread-menuext") || self.app.starts_with("bread-app-runtime") {
            return Err(format!("app {:?} is Cellshock's", self.app));
        }
        // bread-menuext's rules for a menu name, and nothing XML or a shell would read.
        if self.name.is_empty() || self.name.len() > 64 || !self.name.bytes().all(|b| b.is_ascii_alphanumeric() || b" ._-+()".contains(&b)) {
            return Err(format!("name {:?}: letters, digits, spaces and ._-+() only, at most 64", self.name));
        }
        if !(100..=65535).contains(&self.id) { return Err(format!("id {}: bread-menuext takes 100 to 65535", self.id)); }
        if let Some((_, owner)) = RESERVED.iter().find(|(id, _)| *id == self.id) {
            return Err(format!("id {} is {owner}'s", self.id));
        }
        let element = |e: &str| !e.is_empty() && !e.as_bytes()[0].is_ascii_digit() && e.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        match self.service.strip_prefix("com.humanware.app.") {
            Some(rest) if self.service.len() <= 255 && rest.split('.').all(element) => {}
            _ => return Err(format!("service {:?}: com.humanware.app. then D-Bus name elements, as the runtime requires", self.service)),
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
        if !control(&self.description) || !control(&self.maintainer) || !self.depends.iter().all(|d| control(d) && !d.contains(',')) {
            return Err("description, maintainer and depends are one line each".into());
        }
        let reserved = ["launch", "integrate.sh", "manifest", &self.program];
        for (to, _) in &self.files {
            let parts: Vec<&str> = to.split('/').collect();
            if to.starts_with('/') || parts.iter().any(|p| p.is_empty() || *p == "." || *p == "..")
                || !to.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-/+".contains(&b)) {
                return Err(format!("file {to:?}: a relative path in /opt/lib/{} (letters, digits, _.-+)", self.app));
            }
            if reserved.contains(&parts[0]) || parts[0].ends_with(".conf") { return Err(format!("file {to:?} is the package's own")); }
        }
        Ok(())
    }

    /// The launcher's name in /usr/bin, as Cellshock names its apps' (bread-braille-shell).
    pub fn launcher(&self) -> String {
        if self.app.starts_with("bread-") { self.app.clone() } else { format!("bread-{}", self.app) }
    }
    /// The app's directory on the reader.
    pub fn dir(&self) -> String { format!("/opt/lib/{}", self.app) }
}

fn string<'a>(v: &'a Value, key: &str) -> Option<&'a str> { v.get(key).and_then(Value::as_str) }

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
        json!({ "name": "notes", "version": "0.2.0", "manifest_path": "/src/notes/Cargo.toml", "authors": ["A B <a@b>"],
            "targets": [{ "name": "notes", "kind": ["bin"] }, { "name": "demo", "kind": ["example"] }],
            "metadata": { "bread": bread } })
    }

    #[test]
    fn defaults_come_from_the_crate() {
        let c = Config::from_package(&package(json!({ "id": 1100, "name": "notes" })), &Target::Bin(None), None).unwrap();
        assert_eq!((c.app.as_str(), c.service.as_str(), c.version.as_str(), c.program.as_str()),
                   ("notes", "com.humanware.app.notes", "0.2.0-1", "notes"));
        assert_eq!((c.daemon, c.maintainer.as_str(), c.description.as_str()), (true, "A B <a@b>", "notes"));
        assert_eq!(c.depends, DEPENDS);
        assert_eq!(c.launcher(), "bread-notes");
    }

    #[test]
    fn an_example_has_its_own_table() {
        let p = package(json!({ "examples": { "demo": { "id": 2000, "name": "notes demo", "args": ["--daemon"], "revision": 3,
            "files": { "help/en.txt": "assets/en.txt" } } } }));
        let c = Config::from_package(&p, &Target::Example("demo".into()), None).unwrap();
        assert_eq!((c.app.as_str(), c.service.as_str(), c.version.as_str()), ("notes-demo", "com.humanware.app.notes_demo", "0.2.0-3"));
        assert_eq!(c.args, ["--daemon"]);
        assert_eq!(c.files, [("help/en.txt".to_string(), PathBuf::from("/src/notes/assets/en.txt"))]);
        assert_eq!(Config::from_package(&p, &Target::Example("demo".into()), Some(7)).unwrap().version, "0.2.0-7");
        assert!(Config::from_package(&p, &Target::Example("other".into()), None).is_err());
    }

    #[test]
    fn what_the_reader_refuses_is_refused() {
        for bad in [
            json!({ "name": "notes" }),
            json!({ "id": 1100 }),
            json!({ "id": 99, "name": "notes" }),
            json!({ "id": 1004, "name": "notes" }),
            json!({ "id": 1100, "name": "notes\"/>" }),
            json!({ "id": 1100, "name": "notes $(reboot)" }),
            json!({ "id": 1100, "name": "notes", "app": "Notes" }),
            json!({ "id": 1100, "name": "notes", "app": "bread-menuext" }),
            json!({ "id": 1100, "name": "notes", "service": "org.example.notes" }),
            json!({ "id": 1100, "name": "notes", "service": "com.humanware.app.1notes" }),
            json!({ "id": 1100, "name": "notes", "args": ["a b"] }),
            json!({ "id": 1100, "name": "notes", "args": ["$HOME"] }),
            json!({ "id": 1100, "name": "notes", "files": { "../x": "x" } }),
            json!({ "id": 1100, "name": "notes", "files": { "launch": "x" } }),
            json!({ "id": 1100, "name": "notes", "depends": ["a, b"] }),
            json!({ "id": 1100, "name": "notes", "colour": "red" }),
        ] {
            assert!(Config::from_package(&package(bad.clone()), &Target::Bin(None), None).is_err(), "{bad}");
        }
    }
}
