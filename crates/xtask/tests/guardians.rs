//! Pruebas de proceso y cableado de los guards de calidad (SPEC-0262).

#![allow(clippy::expect_used)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;

/// Raiz del workspace RuscaDB (dos niveles sobre `crates/xtask`).
fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates")
        .parent()
        .expect("root")
        .to_path_buf()
}

/// Ejecuta el binario `xtask` con los argumentos dados.
fn run_xtask(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(args)
        .current_dir(workspace_root())
        .output()
        .expect("ejecutar xtask")
}

/// AC-0262-05: politica de lints endurecida y guards cableados en CI y docs.
#[test]
// @spec AC-0262-05
fn test_ac_0262_05_policy_and_ci_wiring() {
    let root = workspace_root();
    let manifest = fs::read_to_string(root.join("Cargo.toml")).expect("Cargo.toml");
    for lint in [
        "missing_docs = \"deny\"",
        "unwrap_used = \"deny\"",
        "expect_used = \"deny\"",
    ] {
        assert!(
            manifest.contains(lint),
            "falta `{lint}` en [workspace.lints]"
        );
    }
    let commands = [
        "cargo xtask check-complexity",
        "cargo xtask check-hygiene",
        "cargo xtask check-features",
    ];
    let ci = fs::read_to_string(root.join(".github/workflows/ci.yml")).expect("ci.yml");
    let release =
        fs::read_to_string(root.join(".github/workflows/release.yml")).expect("release.yml");
    let agents = fs::read_to_string(root.join("AGENTS.md")).expect("AGENTS.md");
    let verification =
        fs::read_to_string(root.join("docs/verification.md")).expect("verification.md");
    let checklist =
        fs::read_to_string(root.join("docs/release-checklist.md")).expect("release-checklist.md");
    for command in commands {
        assert!(ci.contains(command), "ci.yml no ejecuta `{command}`");
        assert!(
            release.contains(command),
            "release.yml no ejecuta `{command}`"
        );
        assert!(
            agents.contains(command),
            "AGENTS.md no documenta `{command}`"
        );
        assert!(
            verification.contains(command),
            "verification.md no documenta `{command}`"
        );
        assert!(
            checklist.contains(command),
            "release-checklist.md no documenta `{command}`"
        );
    }
    assert!(root.join("complexity-baseline.txt").exists());
    assert!(
        fs::read_to_string(root.join("architecture.toml"))
            .expect("architecture.toml")
            .contains("[complexity]")
    );
}

/// AC-0263-03: baseline de API versionado y gate cableado en T1/release/docs.
#[test] // @spec AC-0263-03
fn test_ac_0263_03_api_manifest_baseline_gate() {
    let root = workspace_root();
    assert!(
        root.join("api-baseline.json").exists(),
        "falta api-baseline.json"
    );
    let output = run_xtask(&["api-manifest", "--check", "api-baseline.json"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "api-manifest --check fallo: {stderr} {stdout}"
    );
    assert!(stdout.contains("[OK] api-manifest"), "{stdout}");
    let command = "cargo xtask api-manifest --check api-baseline.json";
    for (relative, label) in [
        (".github/workflows/ci.yml", "ci.yml"),
        (".github/workflows/release.yml", "release.yml"),
        ("AGENTS.md", "AGENTS.md"),
        ("docs/verification.md", "verification.md"),
        ("docs/release-checklist.md", "release-checklist.md"),
    ] {
        let text = fs::read_to_string(root.join(relative)).expect(relative);
        assert!(
            text.contains(command),
            "{label} no ejecuta/documenta `{command}`"
        );
    }
}

/// Los tres guards responden por CLI sobre el workspace real.
#[test]
fn guardians_cli_run_on_workspace() {
    for (command, marker) in [
        ("check-complexity", "[OK] check_complexity"),
        ("check-hygiene", "[OK] check_hygiene"),
        ("check-features", "[OK] check_features"),
    ] {
        let output = run_xtask(&[command]);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "`xtask {command}` fallo: {stderr} {stdout}"
        );
        assert!(
            stdout.contains(marker),
            "`xtask {command}` no imprimio `{marker}`: {stdout}"
        );
    }
}

/// `--update` es el unico argumento aceptado; otro devuelve codigo 2.
#[test]
fn complexity_rejects_unknown_argument() {
    let output = run_xtask(&["check-complexity", "--bogus"]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--bogus"), "{stderr}");
}
