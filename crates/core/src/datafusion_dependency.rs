//! The `datafusion` feature must not turn DataFusion's default features back on.
//!
//! Cargo unions features across the graph, so a downstream crate that depends on
//! `datafusion` with `default-features = false` still links `liblzma` when this
//! crate (or `deltalake-kernel-executor`, which the feature always pulls in)
//! enables DataFusion's defaults. `datafusion-datasource`'s default feature is
//! `compression`, which is the other edge that pulls it in.

use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_manifest(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

/// Inline table for a line-starting `key = { ... }`, including the braces.
fn inline_table<'a>(manifest: &'a str, key: &str) -> Option<&'a str> {
    let prefix = format!("{key} = {{");
    let mut search_from = 0;
    while let Some(rel) = manifest[search_from..].find(&prefix) {
        let start = search_from + rel;
        let at_line_start = start == 0 || manifest.as_bytes()[start - 1] == b'\n';
        if at_line_start {
            let brace = start + prefix.len() - 1;
            let mut depth = 0i32;
            for (offset, ch) in manifest[brace..].char_indices() {
                match ch {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(&manifest[brace..=brace + offset]);
                        }
                    }
                    _ => {}
                }
            }
            return None;
        }
        search_from = start + prefix.len();
    }
    None
}

fn enabled_features(table: &str) -> Vec<String> {
    let Some(features_at) = table.find("features") else {
        return Vec::new();
    };
    let after = &table[features_at..];
    let Some(open) = after.find('[') else {
        return Vec::new();
    };
    let Some(close_rel) = after[open..].find(']') else {
        return Vec::new();
    };
    after[open + 1..open + close_rel]
        .split(',')
        .filter_map(|part| {
            let part = part.trim().trim_matches('"');
            if part.is_empty() {
                None
            } else {
                Some(part.to_string())
            }
        })
        .collect()
}

fn features_section(manifest: &str) -> &str {
    let Some(start) = manifest.find("\n[features]\n") else {
        return "";
    };
    let rest = &manifest[start + 1..];
    match rest[1..].find("\n[") {
        Some(next) => &rest[..next + 1],
        None => rest,
    }
}

/// Features this crate's DataFusion code compiles and runs against.
const REQUIRED_DATAFUSION_FEATURES: &[&str] = &[
    "datetime_expressions",
    "encoding_expressions",
    "nested_expressions",
    "parquet",
    "regex_expressions",
    "sql",
    "string_expressions",
    "unicode_expressions",
];

/// Default DataFusion features that pull in liblzma or that this crate does not use.
const OMITTED_DATAFUSION_FEATURES: &[&str] =
    &["compression", "crypto_expressions", "recursive_protection"];

const DATAFUSION_CRATES: &[&str] = &["datafusion", "datafusion-datasource"];

fn require_default_features_off(problems: &mut Vec<String>, label: &str, manifest: &str) {
    for name in DATAFUSION_CRATES {
        match inline_table(manifest, name) {
            Some(table) if table.contains("default-features = false") => {
                for feature in OMITTED_DATAFUSION_FEATURES {
                    if enabled_features(table)
                        .iter()
                        .any(|enabled| enabled == feature)
                    {
                        problems.push(format!("{label} enables `{feature}` on `{name}`"));
                    }
                }
            }
            Some(_) => problems.push(format!(
                "{label} dependency `{name}` does not set default-features = false"
            )),
            None => problems.push(format!("{label} is missing dependency `{name}`")),
        }
    }
}

fn require_used_features(problems: &mut Vec<String>, label: &str, manifest: &str) {
    let Some(table) = inline_table(manifest, "datafusion") else {
        return;
    };
    let enabled = enabled_features(table);
    for feature in REQUIRED_DATAFUSION_FEATURES {
        if !enabled.iter().any(|enabled| enabled == feature) {
            problems.push(format!(
                "{label} datafusion dependency is missing feature `{feature}`"
            ));
        }
    }
}

#[test]
fn datafusion_dependency_leaves_default_features_off() {
    let root = repo_root();
    let mut problems = Vec::new();

    let workspace = read_manifest(&root.join("Cargo.toml"));
    require_default_features_off(&mut problems, "workspace", &workspace);

    for rel in [
        "crates/core/Cargo.toml",
        "crates/kernel-executor/Cargo.toml",
    ] {
        let manifest = read_manifest(&root.join(rel));
        require_default_features_off(&mut problems, rel, &manifest);
        require_used_features(&mut problems, rel, &manifest);
    }

    let unity = read_manifest(&root.join("crates/catalog-unity/Cargo.toml"));
    match inline_table(&unity, "datafusion") {
        Some(table) if table.contains("default-features = false") => {}
        Some(_) => problems.push(
            "crates/catalog-unity/Cargo.toml dependency `datafusion` does not set default-features = false"
                .to_string(),
        ),
        None => problems.push(
            "crates/catalog-unity/Cargo.toml is missing dependency `datafusion`".to_string(),
        ),
    }

    let core_manifest = read_manifest(&root.join("crates/core/Cargo.toml"));
    let core_features = features_section(&core_manifest);
    for forwarded in [
        "datafusion/compression",
        "datafusion-datasource/compression",
    ] {
        if !core_features.contains(forwarded) {
            problems.push(format!(
                "deltalake-core is missing a compression feature forwarding to `{forwarded}`"
            ));
        }
    }

    let facade_manifest = read_manifest(&root.join("crates/deltalake/Cargo.toml"));
    let facade_features = features_section(&facade_manifest);
    if !facade_features.contains("deltalake-core/compression") {
        problems.push(
            "deltalake does not forward the compression feature to deltalake-core".to_string(),
        );
    }

    assert!(
        problems.is_empty(),
        "DataFusion default features are still enabled:\n{}",
        problems.join("\n")
    );
}
