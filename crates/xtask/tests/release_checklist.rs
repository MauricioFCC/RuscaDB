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
