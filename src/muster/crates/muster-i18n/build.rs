//! Compiles the display-string catalog (`catalog/*.toml`, ADR 0412) into
//! typed key constants and one text table per locale. The TOML files are the
//! one source: the binary carries the compiled tables and never reads a
//! catalog at runtime.
//!
//! Each file is a domain; its stem is the key's module (`file_guard.toml` →
//! `k::file_guard`). Each table in it is one entry:
//!
//! ```toml
//! [failed]
//! en = "The system refused the request: {error}"
//! zh-Hans = "系统拒绝了请求：{error}"
//! note = "Optional context for translators."
//! same = true   # only when zh-Hans is meant to equal en (product names)
//! ```
//!
//! This script rejects what would be wrong at runtime: a missing or empty
//! locale, placeholders that differ between locales, malformed braces, and
//! names that are not snake case. `scripts/check-i18n.py` adds the review
//! checks (untranslated entries, unused keys, hardcoded literals).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    en: String,
    #[serde(rename = "zh-Hans")]
    zh_hans: String,
    #[allow(dead_code)]
    note: Option<String>,
    #[allow(dead_code)]
    same: Option<bool>,
}

fn snake(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// The placeholder names in `text`, or why its braces are malformed.
fn placeholders(text: &str) -> Result<BTreeSet<String>, String> {
    let mut names = BTreeSet::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
            }
            '{' => {
                let mut name = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(c) => name.push(c),
                        None => return Err("unclosed '{'".into()),
                    }
                }
                if !snake(&name) {
                    return Err(format!("placeholder {{{name}}} is not snake case"));
                }
                names.insert(name);
            }
            '}' => return Err("unmatched '}' (write '}}' for a literal brace)".into()),
            _ => {}
        }
    }
    Ok(names)
}

fn main() {
    let dir = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("catalog");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    files.sort();

    let mut problems = Vec::new();
    // domain → key → entry, in file and table order (BTreeMap sorts both).
    let mut domains: BTreeMap<String, BTreeMap<String, Entry>> = BTreeMap::new();
    for path in &files {
        println!("cargo:rerun-if-changed={}", path.display());
        let domain = path.file_stem().unwrap().to_string_lossy().into_owned();
        if !snake(&domain) {
            problems.push(format!(
                "{}: the file name is not snake case",
                path.display()
            ));
            continue;
        }
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let entries: BTreeMap<String, Entry> = match toml::from_str(&text) {
            Ok(entries) => entries,
            Err(e) => {
                problems.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        for (key, entry) in &entries {
            let at = format!("{domain}.{key}");
            if !snake(key) {
                problems.push(format!("{at}: the key is not snake case"));
            }
            if entry.en.trim().is_empty() || entry.zh_hans.trim().is_empty() {
                problems.push(format!("{at}: en and zh-Hans must both be non-empty"));
                continue;
            }
            match (placeholders(&entry.en), placeholders(&entry.zh_hans)) {
                (Ok(en), Ok(zh)) if en != zh => problems.push(format!(
                    "{at}: placeholders differ: en {en:?}, zh-Hans {zh:?}"
                )),
                (Err(e), _) => problems.push(format!("{at}: en: {e}")),
                (_, Err(e)) => problems.push(format!("{at}: zh-Hans: {e}")),
                _ => {}
            }
        }
        domains.insert(domain, entries);
    }
    if !problems.is_empty() {
        panic!(
            "display-string catalog (ADR 0412):\n  {}",
            problems.join("\n  ")
        );
    }

    let mut out = String::new();
    let mut names = Vec::new();
    let mut en = Vec::new();
    let mut zh = Vec::new();
    out.push_str("/// The catalog's keys, one module per `catalog/<domain>.toml`.\n");
    out.push_str("#[allow(missing_docs)]\npub mod k {\n");
    for (domain, entries) in &domains {
        writeln!(out, "    pub mod {domain} {{").unwrap();
        for (key, entry) in entries {
            let index = names.len();
            writeln!(out, "        #[doc = {:?}]", entry.en).unwrap();
            writeln!(
                out,
                "        pub const {}: crate::Key = crate::Key({index});",
                key.to_ascii_uppercase()
            )
            .unwrap();
            names.push(format!("{domain}.{key}"));
            en.push(entry.en.clone());
            zh.push(entry.zh_hans.clone());
        }
        out.push_str("    }\n");
    }
    out.push_str("}\n");
    let table = |name: &str, values: &[String]| {
        let mut s = format!("static {name}: [&str; {}] = [\n", values.len());
        for value in values {
            writeln!(s, "    {value:?},").unwrap();
        }
        s.push_str("];\n");
        s
    };
    out.push_str(&table("NAMES", &names));
    out.push_str(&table("EN", &en));
    out.push_str(&table("ZH_HANS", &zh));
    let dest = Path::new(&std::env::var("OUT_DIR").unwrap()).join("catalog.rs");
    std::fs::write(&dest, out).unwrap_or_else(|e| panic!("write {}: {e}", dest.display()));
}
