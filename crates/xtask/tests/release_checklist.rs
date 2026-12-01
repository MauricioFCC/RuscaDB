//! SPEC-0213 — checklist de release offline.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn python_interpreter() -> String {
    for candidate in ["python", "python3"] {
        if let Ok(output) = Command::new(candidate).arg("--version").output()
            && output.status.success()
        {
            return candidate.to_string();
        }
    }
    panic!("falta Python para verificar SPEC-0213");
}

fn run_validator(root: &Path) -> Output {
    let script = workspace_root()
        .join("scripts")
        .join("check_release_checklist.py");
    Command::new(python_interpreter())
        .arg(script)
        .arg("--dry-run")
        .arg("--root")
        .arg(root)
        .output()
        .unwrap_or_else(|error| panic!("no se pudo ejecutar el validador: {error}"))
}

/// AC-0213-01 — el repositorio pasa la checklist offline.
#[test] // @spec AC-0213-01
fn test_ac_0213_01_release_checklist_ok() {
    let output = run_validator(&workspace_root());
    let text = String::from_utf8_lossy(&output.stdout);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{text}\n{errors}");
    assert!(text.contains("release-checklist"), "{text}");
    assert!(text.contains("OK"), "{text}");
}

/// AC-0213-03 — el generador SBOM produce CycloneDX desde metadata.
#[test] // @spec AC-0213-03
fn test_ac_0213_03_sbom_generator() {
    let dir = tempfile::tempdir().expect("dir");
    let metadata = dir.path().join("metadata.json");
    let output = dir.path().join("bom.json");
    std::fs::write(
        &metadata,
        r#"{"packages":[{"name":"ruscadb","version":"0.1.0","license":"Apache-2.0"},{"name":"serde","version":"1.0.0"}]}"#,
    )
    .expect("metadata");
    let script = workspace_root().join("scripts").join("generate_sbom.py");
    let status = Command::new(python_interpreter())
        .arg(script)
        .arg("--metadata-json")
        .arg(&metadata)
        .arg("--version")
        .arg("0.1.0")
        .arg("--output")
        .arg(&output)
        .status()
        .expect("sbom");
    assert!(status.success());
    let bom: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&output).expect("output")).expect("json");
    assert_eq!(bom["bomFormat"], "CycloneDX");
    assert_eq!(bom["metadata"]["component"]["version"], "0.1.0");
    assert_eq!(bom["components"].as_array().expect("components").len(), 2);
}

/// AC-0213-02 — una raíz incompleta falla con incidencias.
#[test] // @spec AC-0213-02
fn test_ac_0213_02_release_checklist_detects_gaps() {
    let dir = tempfile::tempdir().expect("dir");
    let output = run_validator(dir.path());
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{errors}");
    assert!(errors.contains("release-checklist"), "{errors}");
    assert!(errors.contains("incidencias"), "{errors}");
}
