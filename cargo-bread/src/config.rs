//! What to build: the program a `cargo metadata` package entry names, and the functions
//! `[package.metadata.bread]` lets use NEON after checking the CPU (`checked-simd`). Packaging
//! (the menu entry, the boot hook, the package itself) is breadpkg's: see README.md.
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// The program's name: the binary's or the example's, as cargo builds it.
    pub program: String,
    /// Functions that use NEON or d16-d31 only after checking the CPU has them, as ring's do
    /// (symbol names, `*` matching anything).
    pub checked_simd: Vec<String>,
}

/// Which of the package's targets to build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target { Bin(Option<String>), Example(String) }

impl Config {
    /// From `cargo metadata`'s entry for the package.
    pub fn from_package(package: &Value, target: &Target) -> Result<Config, String> {
        let bread = &package["metadata"]["bread"];
        let (meta, program) = match target {
            Target::Example(example) => {
                if !has_target(package, "example", example) { return Err(format!("no example {example}")); }
                (&bread["examples"][example], example.clone())
            }
            Target::Bin(bin) => {
                let bins: Vec<&str> = targets(package, "bin");
                let program = match bin {
                    Some(bin) if bins.contains(&bin.as_str()) => bin.clone(),
                    Some(bin) => return Err(format!("no binary {bin}")),
                    None if bins.len() == 1 => bins[0].to_string(),
                    None if bins.is_empty() => return Err("the package has no binary; pass --example".into()),
                    None => return Err(format!("the package has several binaries ({}); pass --bin", bins.join(", "))),
                };
                (bread, program)
            }
        };
        if !meta.is_null() {
            let known: &[&str] = if matches!(target, Target::Bin(_)) { &["checked-simd", "examples"] } else { &["checked-simd"] };
            known_keys(meta, known)?;
        }
        Ok(Config { program, checked_simd: strings(meta, "checked-simd")? })
    }
}

fn strings(v: &Value, key: &str) -> Result<Vec<String>, String> {
    match &v[key] {
        Value::Null => Ok(Vec::new()),
        Value::Array(a) => a.iter().map(|v| v.as_str().map(str::to_string).ok_or(format!("`{key}` is a list of strings"))).collect(),
        _ => Err(format!("`{key}` is a list of strings")),
    }
}

fn targets<'a>(package: &'a Value, kind: &str) -> Vec<&'a str> {
    package["targets"].as_array().into_iter().flatten()
        .filter(|t| t["kind"].as_array().is_some_and(|k| k.iter().any(|k| k == kind)))
        .filter_map(|t| t["name"].as_str()).collect()
}
fn has_target(package: &Value, kind: &str, name: &str) -> bool { targets(package, kind).contains(&name) }

/// The table holds only what this tool reads; what packaging took before 0.2 is breadpkg's now.
fn known_keys(meta: &Value, known: &[&str]) -> Result<(), String> {
    let Some(map) = meta.as_object() else { return Err("[package.metadata.bread] is a table".into()) };
    match map.keys().find(|k| !known.contains(&k.as_str())) {
        Some(k) => Err(format!("unknown key `{k}` in the bread metadata: it holds only checked-simd, and the app's \
            package is a breadpkg recipe (see cargo-bread's README)")),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn package(bread: Value) -> Value {
        json!({ "name": "notes", "version": "0.2.0", "manifest_path": "/src/notes/Cargo.toml",
                "targets": [{ "name": "notes", "kind": ["bin"] }, { "name": "demo", "kind": ["example"] }],
                "metadata": { "bread": bread } })
    }

    #[test]
    fn the_program_is_the_binary_or_the_example() {
        let c = Config::from_package(&package(Value::Null), &Target::Bin(None)).unwrap();
        assert_eq!((c.program.as_str(), c.checked_simd.len()), ("notes", 0));
        let c = Config::from_package(&package(json!({ "examples": { "demo": { "checked-simd": ["ring_*"] } } })),
                                     &Target::Example("demo".into())).unwrap();
        assert_eq!((c.program.as_str(), c.checked_simd.as_slice()), ("demo", &["ring_*".to_string()][..]));
        assert!(Config::from_package(&package(Value::Null), &Target::Example("other".into())).is_err());
        assert!(Config::from_package(&package(Value::Null), &Target::Bin(Some("other".into()))).is_err());
    }

    #[test]
    fn packaging_keys_point_to_breadpkg() {
        let e = Config::from_package(&package(json!({ "app-id": "com.example.notes" })), &Target::Bin(None)).unwrap_err();
        assert!(e.contains("breadpkg recipe"), "{e}");
        assert!(Config::from_package(&package(json!({ "checked-simd": "ring" })), &Target::Bin(None)).is_err());
    }
}
