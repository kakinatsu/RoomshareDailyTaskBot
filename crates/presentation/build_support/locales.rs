//! Shared by build.rs and the build-contract tests. Never overwrite duplicate JSON keys.
use serde::de::{self, MapAccess, Visitor};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::{fs, path::Path};

struct Resources(BTreeMap<String, String>);
impl<'de> Deserialize<'de> for Resources {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Unique;
        impl<'de> Visitor<'de> for Unique {
            type Value = Resources;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object of unique locale keys and string values")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut resources = BTreeMap::new();
                while let Some((key, value)) = map.next_entry::<String, String>()? {
                    if resources.insert(key.clone(), value).is_some() {
                        return Err(de::Error::custom(format!("duplicate locale key: {key}")));
                    }
                }
                Ok(Resources(resources))
            }
        }
        deserializer.deserialize_map(Unique)
    }
}

fn identifier(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().next().unwrap().is_ascii_lowercase()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn placeholders(value: &str) -> Result<BTreeSet<&str>, String> {
    let mut names = BTreeSet::new();
    let mut rest = value;
    while let Some(index) = rest.find(['{', '}']) {
        rest = rest.get(index..).unwrap_or_default();
        if let Some(after) = rest.strip_prefix("{{").or_else(|| rest.strip_prefix("}}")) {
            rest = after;
            continue;
        }
        let Some(after_open) = rest.strip_prefix('{') else {
            return Err("unmatched closing brace".into());
        };
        let Some((name, after_close)) = after_open.split_once('}') else {
            return Err("unclosed placeholder".into());
        };
        if !identifier(name) {
            return Err(format!("expected a named placeholder, found {{{name}}}"));
        }
        names.insert(name);
        rest = after_close;
    }
    Ok(names)
}

/// The Rust sources under `directory`, including its subdirectories.
pub fn sources(directory: &Path) -> Vec<String> {
    let mut found = vec![];
    let mut entries: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            found.extend(sources(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(fs::read_to_string(path).unwrap());
        }
    }
    found
}

/// Call sites use a literal key. Generated macro arms require exactly the named
/// arguments in alphabetical order; Rust rejects missing, extra or misspelled names.
pub fn generate(json: &str, sources: &[String]) -> Result<String, String> {
    let Resources(resources) = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut used = BTreeSet::new();
    for source in sources {
        for call in source.split("ja!(").skip(1) {
            let mut stream =
                serde_json::Deserializer::from_str(call.trim_start()).into_iter::<String>();
            let key = stream
                .next()
                .ok_or("missing literal locale key")?
                .map_err(|e| e.to_string())?;
            if !resources.contains_key(&key) {
                return Err(format!("missing locale key: {key}"));
            }
            used.insert(key);
        }
    }
    let mut output = String::from("macro_rules! ja {\n");
    for (key, value) in &resources {
        if key.split('.').count() < 2 || !key.split('.').all(identifier) {
            return Err(format!("expected a purpose-based locale key: {key}"));
        }
        if !used.contains(key) {
            return Err(format!("unused locale key: {key}"));
        }
        let names = placeholders(value).map_err(|e| format!("{key}: {e}"))?;
        let key = serde_json::to_string(key).unwrap();
        let value = serde_json::to_string(value).unwrap();
        if names.is_empty() {
            output.push_str(&format!("({key}) => {{ {value} }};\n"));
        } else {
            let parameters = names
                .iter()
                .map(|n| format!(", {n} = ${n}:expr"))
                .collect::<String>();
            let arguments = names
                .iter()
                .map(|n| format!(", {n} = ${n}"))
                .collect::<String>();
            output.push_str(&format!(
                "({key}{parameters} $(,)?) => {{ format!({value}{arguments}) }};\n"
            ));
        }
    }
    output.push_str("}\n");
    Ok(output)
}
