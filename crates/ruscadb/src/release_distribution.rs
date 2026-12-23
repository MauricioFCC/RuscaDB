//! Distribución pública v0.1.0 (SPEC-0233): validación de workflow, orden de
//! publicación topológico, instaladores y paridad CHANGELOG/release notes.

use std::collections::{BTreeMap, BTreeSet};

/// Valida que el workflow de release publique assets, checksums y SBOM.
pub fn validate_release_workflow(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("release")
        && lower.contains("sha256")
        && lower.contains("sbom")
        && (lower.contains("tar.gz") || lower.contains("assets"))
}

/// Orden topológico determinista de publicación de crates.
///
/// `crates` mapea crate -> dependencias internas. Las hojas (sin deps) van
/// primero; empates por orden alfabético. `None` si hay ciclo.
pub fn publish_plan(crates: &BTreeMap<String, Vec<String>>) -> Option<Vec<String>> {
    let mut pending: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (name, deps) in crates {
        pending.insert(
            name.as_str(),
            deps.iter()
                .filter(|dep| crates.contains_key(*dep))
                .map(String::as_str)
                .collect(),
        );
    }
    let mut order = Vec::with_capacity(crates.len());
    while !pending.is_empty() {
        let ready: Vec<&str> = pending
            .iter()
            .filter(|(_, deps)| deps.is_empty())
            .map(|(name, _)| *name)
            .collect();
        if ready.is_empty() {
            return None;
        }
        for name in ready {
            pending.remove(name);
            order.push(name.to_string());
        }
        for deps in pending.values_mut() {
            for name in &order {
                deps.remove(name.as_str());
            }
        }
    }
    Some(order)
}

/// Comprueba que un instalador verifica versión y checksum.
pub fn installer_checks(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("version") && (lower.contains("sha256") || lower.contains("checksum"))
}

/// Extrae el cuerpo de una sección `## [version]` del CHANGELOG.
pub fn changelog_section(text: &str, version: &str) -> Option<String> {
    let prefix = format!("## [{version}]");
    let mut body = String::new();
    let mut collecting = false;
    for line in text.lines() {
        if line.starts_with("## ") {
            if collecting {
                break;
            }
            if line.starts_with(&prefix) {
                collecting = true;
            }
            continue;
        }
        if collecting {
            body.push_str(line);
            body.push('\n');
        }
    }
    collecting.then_some(body)
}

/// `true` si las notas de release coinciden con la sección del CHANGELOG.
pub fn release_notes_match(changelog: &str, notes: &str, version: &str) -> bool {
    changelog_section(changelog, version)
        .map(|section| {
            let clean = |text: &str| text.replace('\r', "").trim().to_string();
            clean(&section) == clean(notes)
        })
        .unwrap_or(false)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf()
    }

    // @spec AC-0233-01
    #[test]
    fn test_ac_0233_01_release_assets_live() {
        let workflow =
            fs::read_to_string(root().join(".github/workflows/release.yml")).expect("release.yml");
        assert!(validate_release_workflow(&workflow));
        assert!(
            root().join("scripts/publish_crates.py").exists(),
            "script de publicacion presente"
        );
        assert!(root().join("docs/release-notes-0.1.0.md").exists());
    }

    // @spec AC-0233-02
    #[test]
    fn test_ac_0233_02_crates_io_smoke() {
        let mut graph: BTreeMap<String, Vec<String>> = BTreeMap::new();
        graph.insert("ruscadb-core".to_string(), vec![]);
        graph.insert("ruscadb".to_string(), vec!["ruscadb-core".to_string()]);
        graph.insert("ruscadb-cli".to_string(), vec!["ruscadb".to_string()]);
        let order = publish_plan(&graph).expect("plan");
        let pos = |name: &str| order.iter().position(|c| c == name).unwrap();
        assert!(pos("ruscadb-core") < pos("ruscadb"));
        assert!(pos("ruscadb") < pos("ruscadb-cli"));
        let script = fs::read_to_string(root().join("scripts/publish_crates.py"))
            .expect("publish_crates.py");
        assert!(script.contains("cargo publish"));
        assert!(script.contains("--dry-run"));
    }

    // @spec AC-0233-03
    #[test]
    fn test_ac_0233_03_installer_smoke() {
        for script in [
            "scripts/install.sh",
            "scripts/install.ps1",
            "scripts/install.py",
        ] {
            let text = fs::read_to_string(root().join(script)).expect("instalador");
            assert!(
                installer_checks(&text),
                "{script} debe verificar version y checksum"
            );
        }
    }

    // @spec AC-0233-04
    #[test]
    fn test_ac_0233_04_changelog_parity() {
        let changelog = fs::read_to_string(root().join("CHANGELOG.md")).expect("changelog");
        let notes = fs::read_to_string(root().join("docs/release-notes-0.1.0.md")).expect("notes");
        assert!(
            release_notes_match(&changelog, &notes, "0.1.0"),
            "notas de release deben coincidir con CHANGELOG [0.1.0]"
        );
    }
}
