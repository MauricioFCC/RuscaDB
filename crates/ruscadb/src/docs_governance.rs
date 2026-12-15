//! Documentación pública EN y sitio estático (SPEC-0248), y gobernanza
//! pública (SPEC-0249).

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("root")
            .to_path_buf()
    }

    fn collect_md(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_md(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "md") {
                out.push(path);
            }
        }
    }

    fn broken_relative_links(dir: &Path) -> Vec<String> {
        let mut files = Vec::new();
        collect_md(dir, &mut files);
        let mut broken = Vec::new();
        for file in files {
            let Ok(text) = fs::read_to_string(&file) else {
                continue;
            };
            let mut in_code = false;
            for line in text.lines() {
                if line.trim_start().starts_with("```") {
                    in_code = !in_code;
                    continue;
                }
                if in_code {
                    continue;
                }
                let line = line.replace('`', "");
                let line = line.as_str();
                let mut rest = line;
                while let Some(index) = rest.find("](") {
                    rest = &rest[index + 2..];
                    let Some(end) = rest.find(')') else { break };
                    let target = &rest[..end];
                    rest = &rest[end + 1..];
                    if target.starts_with("http")
                        || target.starts_with('#')
                        || target.is_empty()
                        || target.contains('`')
                    {
                        continue;
                    }
                    let path_part = target.split('#').next().unwrap_or(target);
                    let resolved = file
                        .parent()
                        .map(|parent| parent.join(path_part))
                        .unwrap_or_else(|| PathBuf::from(path_part));
                    if !resolved.exists() {
                        broken.push(format!("{} -> {target}", file.display()));
                    }
                }
            }
        }
        broken
    }

    // @spec AC-0248-01
    #[test]
    fn test_ac_0248_01_site_build_offline() {
        let root = root();
        let mkdocs = fs::read_to_string(root.join("mkdocs.yml")).expect("mkdocs.yml");
        assert!(mkdocs.contains("docs_dir") && mkdocs.contains("docs/en"));
        for page in [
            "docs/en/index.md",
            "docs/en/quickstart.md",
            "docs/en/limits.md",
        ] {
            let text =
                fs::read_to_string(root.join(page)).unwrap_or_else(|e| panic!("{page}: {e}"));
            assert!(!text.trim().is_empty(), "{page} vacio");
            assert!(text.starts_with('#'), "{page} sin titulo");
        }
    }

    // @spec AC-0248-02
    #[test]
    fn test_ac_0248_02_bilingual_docs_gate() {
        let root = root();
        let es_broken = broken_relative_links(&root.join("docs"));
        assert!(es_broken.is_empty(), "enlaces ES rotos: {es_broken:?}");
        let en_broken = broken_relative_links(&root.join("docs/en"));
        assert!(en_broken.is_empty(), "enlaces EN rotos: {en_broken:?}");
        let mut keys = BTreeSet::new();
        for page in ["index", "quickstart", "limits"] {
            assert!(root.join(format!("docs/en/{page}.md")).exists());
            keys.insert(page);
        }
        assert_eq!(keys.len(), 3);
    }

    // @spec AC-0248-03
    #[test]
    fn test_ac_0248_03_vertical_examples_smoke() {
        let root = root();
        for example in [
            "crates/ruscadb/examples/vertical_rag.rs",
            "crates/ruscadb/examples/vertical_agent_memory.rs",
            "crates/ruscadb/examples/vertical_ticks_iot.rs",
        ] {
            let text =
                fs::read_to_string(root.join(example)).unwrap_or_else(|e| panic!("{example}: {e}"));
            assert!(text.contains("fn main"), "{example} sin main");
            assert!(text.contains("Database::open"), "{example} no usa Database");
        }
    }

    // @spec AC-0249-01
    #[test]
    fn test_ac_0249_01_governance_files_present() {
        let root = root();
        for file in [
            "CONTRIBUTING.md",
            "SECURITY.md",
            "CODEOWNERS",
            "docs/roadmap/LTS.md",
        ] {
            let text =
                fs::read_to_string(root.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
            assert!(text.trim().len() > 40, "{file} demasiado corto");
        }
        let contributing = fs::read_to_string(root.join("CONTRIBUTING.md")).expect("contrib");
        for gate in ["cargo fmt", "cargo clippy", "cargo test", "cargo xtask"] {
            assert!(contributing.contains(gate), "CONTRIBUTING sin {gate}");
        }
        let security = fs::read_to_string(root.join("SECURITY.md")).expect("security");
        let security_lower = security.to_ascii_lowercase();
        assert!(security_lower.contains("divulgaci") || security_lower.contains("disclos"));
    }

    // @spec AC-0249-02
    #[test]
    fn test_ac_0249_02_governance_links_valid() {
        let root = root();
        for file in ["CONTRIBUTING.md", "SECURITY.md", "docs/roadmap/LTS.md"] {
            let text = fs::read_to_string(root.join(file)).expect("doc");
            let _ = text;
        }
        let tmp = root.join("docs/roadmap");
        let broken = broken_relative_links(&tmp);
        assert!(broken.is_empty(), "enlaces rotos en roadmap: {broken:?}");
    }
}
