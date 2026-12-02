//! # xtask
//!
//! Tareas de desarrollo de RuscaDB ejecutadas con `cargo xtask <comando>`.
//!
//! Comandos:
//! - `trace`: verifica la trazabilidad SDD (cada AC en `specs/*.md` tiene un
//!   test existente en el workspace). Gate T1.
//! - `contract`: verifica el contrato bidireccional (K1: todo `test_ac_*`
//!   numérico con marcador `@spec`; K2: sin marcadores huérfanos; K3: toda
//!   spec `implemented` trazada). Gate T1 (SPEC-0061).
//! - `judge <diff>`: rúbricas deterministas sobre un diff con veredicto
//!   (puerta T2 v0, SPEC-0061; sin el path lee stdin).
//! - `red <spec>`: gate RED-first (SPEC-0094) para specs `planned`/`draft`:
//!   exige que los tests citados por sus ACs fallen antes de implementar.
//! - `check-size [--update]`: ratchet de tamaño por fichero (SPEC-0214);
//!   congela los `.rs` sobre el umbral de `architecture.toml` y solo baja.
//! - `gc [--apply] [--all] [--max-age-hours N] [--json] [--root DIR]`:
//!   recolector de artefactos regenerables (`target/`, `mutants.out*`, ...)
//!   con allowlist y dry-run por defecto (SPEC-0192).
//!
//! Sin dependencias externas en runtime (solo `std` + `serde_json`) para
//! mantener el bootstrap liviano.

mod bench;
mod gc;
mod guards;
mod judge;
mod red;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "trace".to_string());
    match command.as_str() {
        "trace" => trace(),
        "contract" => contract_cmd(),
        "judge" => judge_cmd(args.next()),
        "red" => red_cmd(args.next()),
        "check-architecture" => guard_cmd(guards::check_architecture),
        "check-size" => size_cmd(args.collect()),
        "check-unsafe" => guard_cmd(guards::check_unsafe),
        "check-specs" => guard_cmd(guards::check_specs),
        "gen-specs-index" => guard_cmd(guards::gen_specs_index),
        "mutation-score" => mutation_score_cmd(args.collect()),
        "check-commits" => check_commits_cmd(args.collect()),
        "check-changelog" => check_changelog_cmd(args.collect()),
        "audit" => guard_cmd(guards::audit),
        "gc" => gc_cmd(args.collect()),
        "bench-gate" => bench_gate_cmd(args.collect()),
        other => {
            eprintln!(
                "comando desconocido: {other} (disponibles: trace, contract, judge, red, \
                 check-architecture, check-size, check-unsafe, check-specs, gen-specs-index, \
                 mutation-score, check-commits, check-changelog, audit, gc, bench-gate)"
            );
            ExitCode::FAILURE
        }
    }
}

/// `check-size [--update]`: ratchet de tamaño por fichero (SPEC-0214).
fn size_cmd(args: Vec<String>) -> ExitCode {
    let mut update = false;
    for arg in args {
        match arg.as_str() {
            "--update" => update = true,
            other => {
                eprintln!(
                    "uso: cargo xtask check-size [--update] (argumento desconocido: {other})"
                );
                return ExitCode::from(2);
            }
        }
    }
    let Some(root) = workspace_root() else {
        eprintln!("[FAIL] xtask check-size: no se pudo determinar la raiz del workspace");
        return ExitCode::from(2);
    };
    match guards::check_size(&root, update) {
        Ok(()) => ExitCode::SUCCESS,
        Err(detail) => {
            eprintln!("[FAIL] {detail}");
            ExitCode::FAILURE
        }
    }
}

/// `check-commits [--range A..B | --file ruta | --message texto]`.
fn check_commits_cmd(args: Vec<String>) -> ExitCode {
    match guards::check_commits(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(detail) => {
            eprintln!("[FAIL] {detail}");
            exit_for(&detail)
        }
    }
}

/// Codigo de salida: 2 para errores de entrada, 1 para incumplimientos.
fn exit_for(detail: &str) -> ExitCode {
    let input_error = detail.starts_with("sin mensajes")
        || detail.starts_with("uso:")
        || detail.contains("no se pudo leer")
        || detail.contains("No such file")
        || detail.contains("argumento desconocido");
    if input_error {
        ExitCode::from(2)
    } else {
        ExitCode::FAILURE
    }
}

/// `check-changelog [ruta] [--tag vX.Y.Z] [--notes-out fichero]`.
fn check_changelog_cmd(args: Vec<String>) -> ExitCode {
    let mut path = PathBuf::from("CHANGELOG.md");
    let mut tag = None;
    let mut notes_out = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--tag" => {
                index += 1;
                tag = args.get(index).cloned();
            }
            "--notes-out" => {
                index += 1;
                notes_out = args.get(index).map(PathBuf::from);
            }
            value => path = PathBuf::from(value),
        }
        index += 1;
    }
    if !path.exists() {
        eprintln!(
            "[FAIL] no se pudo leer '{}': fichero inexistente",
            path.display()
        );
        return ExitCode::from(2);
    }
    match guards::check_changelog(&path, tag.as_deref(), notes_out.as_deref()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(detail) => {
            eprintln!("[FAIL] {detail}");
            exit_for(&detail)
        }
    }
}

/// `gc [--apply] [--all] [--max-age-hours N] [--json] [--root DIR]`.
///
/// Recolecta artefactos regenerables. Por defecto es dry-run y conserva lo
/// más reciente que 24 h; `--all` ignora la antigüedad.
fn gc_cmd(args: Vec<String>) -> ExitCode {
    let mut options = gc::GcOptions::default();
    let mut root = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--apply" => options.apply = true,
            "--dry-run" => options.apply = false,
            "--all" => options.all = true,
            "--json" => options.json = true,
            "--max-age-hours" => {
                index += 1;
                let Some(value) = args.get(index).and_then(|value| value.parse::<u64>().ok())
                else {
                    eprintln!(
                        "uso: cargo xtask gc [--apply] [--all] [--max-age-hours N] [--json] [--root DIR]"
                    );
                    return ExitCode::from(2);
                };
                options.max_age = std::time::Duration::from_secs(value.saturating_mul(3600));
            }
            "--root" => {
                index += 1;
                let Some(value) = args.get(index) else {
                    eprintln!("uso: cargo xtask gc --root <directorio>");
                    return ExitCode::from(2);
                };
                root = Some(PathBuf::from(value));
            }
            other => {
                eprintln!("argumento desconocido: {other}");
                return ExitCode::from(2);
            }
        }
        index += 1;
    }
    let Some(root) = root.or_else(workspace_root) else {
        eprintln!("[FAIL] xtask gc: no se pudo determinar la raíz del workspace");
        return ExitCode::FAILURE;
    };
    match gc::collect(&root, &options) {
        Ok(report) => {
            if options.json {
                println!("{}", gc::report_json(&report));
            } else {
                println!(
                    "[gc] root={} dry_run={} candidates={} total={} B removed={} B",
                    report.root.display(),
                    report.dry_run,
                    report.candidates.len(),
                    report.total_bytes,
                    report.removed_bytes
                );
                for candidate in &report.candidates {
                    println!(
                        "  - {} {} ({} B, {} s)",
                        candidate.action.as_str(),
                        candidate.path.display(),
                        candidate.bytes,
                        candidate.age.as_secs()
                    );
                }
                for warning in &report.warnings {
                    eprintln!("  ~ {warning}");
                }
                for error in &report.errors {
                    eprintln!("  ! {error}");
                }
            }
            if report.errors.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(detail) => {
            eprintln!("[FAIL] {detail}");
            ExitCode::FAILURE
        }
    }
}

/// Ejecuta un guard que solo necesita la raiz del workspace.
fn guard_cmd(check: fn(&Path) -> Result<(), String>) -> ExitCode {
    let Some(root) = workspace_root() else {
        eprintln!("[FAIL] xtask: no se pudo determinar la raiz del workspace");
        return ExitCode::from(2);
    };
    match check(&root) {
        Ok(()) => ExitCode::SUCCESS,
        Err(detail) => {
            eprintln!("[FAIL] {detail}");
            ExitCode::FAILURE
        }
    }
}

/// `mutation-score [--threshold N] [--allow-empty] <outcomes.json...>`.
fn mutation_score_cmd(args: Vec<String>) -> ExitCode {
    let mut threshold = 85.0_f64;
    let mut allow_empty = false;
    let mut paths = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--threshold" => {
                index += 1;
                let Some(value) = args.get(index).and_then(|value| value.parse().ok()) else {
                    eprintln!(
                        "uso: cargo xtask mutation-score [--threshold N] [--allow-empty] <json...>"
                    );
                    return ExitCode::from(2);
                };
                threshold = value;
            }
            "--allow-empty" => allow_empty = true,
            value => paths.push(PathBuf::from(value)),
        }
        index += 1;
    }
    if paths.is_empty() {
        eprintln!("uso: cargo xtask mutation-score [--threshold N] [--allow-empty] <json...>");
        return ExitCode::from(2);
    }
    match guards::mutation_score(&paths, threshold, allow_empty) {
        Ok(()) => ExitCode::SUCCESS,
        Err(detail) => {
            eprintln!("[FAIL] {detail}");
            ExitCode::FAILURE
        }
    }
}

/// `bench-gate --baseline <json> --head <json> [--max-qps-drop PCT] [--max-p95-increase PCT]`.
///
/// Compara dos reportes JSON de benchmarks (SPEC-0198) y falla si el QPS cae
/// más del umbral o si p95 sube más del umbral.
fn bench_gate_cmd(args: Vec<String>) -> ExitCode {
    const USAGE: &str = "uso: cargo xtask bench-gate --baseline <json> --head <json> \
                         [--max-qps-drop PCT] [--max-p95-increase PCT]";
    let mut baseline = None;
    let mut head = None;
    let mut thresholds = bench::BenchThresholds::default();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--baseline" => {
                index += 1;
                let Some(value) = args.get(index) else {
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                };
                baseline = Some(PathBuf::from(value));
            }
            "--head" => {
                index += 1;
                let Some(value) = args.get(index) else {
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                };
                head = Some(PathBuf::from(value));
            }
            "--max-qps-drop" => {
                index += 1;
                let Some(value) = parse_pct(args.get(index)) else {
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                };
                thresholds.max_qps_drop_pct = value;
            }
            "--max-p95-increase" => {
                index += 1;
                let Some(value) = parse_pct(args.get(index)) else {
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                };
                thresholds.max_p95_increase_pct = value;
            }
            other => {
                eprintln!("argumento desconocido: {other}");
                return ExitCode::from(2);
            }
        }
        index += 1;
    }
    let (Some(baseline), Some(head)) = (baseline, head) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let baseline = match read_json(&baseline) {
        Ok(value) => value,
        Err(detail) => {
            eprintln!("[FAIL] {detail}");
            return ExitCode::from(2);
        }
    };
    let head = match read_json(&head) {
        Ok(value) => value,
        Err(detail) => {
            eprintln!("[FAIL] {detail}");
            return ExitCode::from(2);
        }
    };
    match bench::evaluate(&baseline, &head, &thresholds) {
        Ok(detail) => {
            println!("{detail}");
            ExitCode::SUCCESS
        }
        Err(detail) => {
            eprintln!("{detail}");
            ExitCode::FAILURE
        }
    }
}

/// Parsea un porcentaje finito en `0..=100` (umbrales del `bench-gate`).
fn parse_pct(value: Option<&String>) -> Option<f64> {
    let parsed = value?.parse::<f64>().ok()?;
    (parsed.is_finite() && (0.0..=100.0).contains(&parsed)).then_some(parsed)
}

/// Tope de tamaño para los JSON del `bench-gate` (8 MiB).
const MAX_BENCH_JSON_BYTES: u64 = 8 * 1024 * 1024;

/// Lee y parsea un JSON de un path.
fn read_json(path: &Path) -> Result<serde_json::Value, String> {
    read_json_with_limit(path, MAX_BENCH_JSON_BYTES)
}

/// Lee un JSON rechazando ficheros mayores que `max_bytes`.
fn read_json_with_limit(path: &Path, max_bytes: u64) -> Result<serde_json::Value, String> {
    let metadata = fs::metadata(path)
        .map_err(|error| format!("no se pudo leer '{}': {error}", path.display()))?;
    if metadata.len() > max_bytes {
        return Err(format!(
            "JSON '{}' demasiado grande ({} B > {} B)",
            path.display(),
            metadata.len(),
            max_bytes
        ));
    }
    let text = fs::read_to_string(path)
        .map_err(|error| format!("no se pudo leer '{}': {error}", path.display()))?;
    serde_json::from_str(&text)
        .map_err(|error| format!("JSON inválido en '{}': {error}", path.display()))
}

/// Ejecuta el gate RED-first sobre un spec en curso (`cargo xtask red <spec>`).
///
/// Args:
///     spec_path: Ruta del spec (`specs/<feature>.md`), relativa a la raíz del
///         workspace o absoluta.
///
/// Returns:
///     `0` si los tests del spec son RED (evidencia de test-first); `1` si ya
///     pasan (sin evidencia RED); `2` si el spec no aplica (no está en curso,
///     no cita tests o no se pudo leer/ejecutar).
fn red_cmd(spec_path: Option<String>) -> ExitCode {
    let Some(spec_path) = spec_path else {
        eprintln!("uso: cargo xtask red <specs/<feature>.md>");
        return ExitCode::from(2);
    };
    let Some(root) = workspace_root() else {
        eprintln!("[FAIL] xtask red: no se pudo determinar la raíz del workspace");
        return ExitCode::from(2);
    };
    let path = if Path::new(&spec_path).is_absolute() {
        PathBuf::from(&spec_path)
    } else {
        root.join(&spec_path)
    };
    let Ok(text) = fs::read_to_string(&path) else {
        eprintln!("[FAIL] xtask red: no se pudo leer {spec_path}");
        return ExitCode::from(2);
    };
    let spec = red::parse_spec(&text);
    if !red::is_in_progress(&spec.status) {
        eprintln!(
            "[FAIL] xtask red: {spec_path} declara status '{}'; el gate RED-first solo \
             aplica a specs 'planned'/'draft'",
            spec.status
        );
        return ExitCode::from(2);
    }
    if spec.tests.is_empty() {
        eprintln!("[FAIL] xtask red: {spec_path} no cita ningún test en sus ACs");
        return ExitCode::from(2);
    }

    let mut command = Command::new("cargo");
    command.arg("test");
    if spec.crates.is_empty() {
        command.arg("--workspace");
    } else {
        for krate in &spec.crates {
            command.arg("-p").arg(krate);
        }
    }
    command.arg("--all-features");
    command.arg("--no-fail-fast");
    command.args(["--", "--exact"]);
    command.args(&spec.tests);
    let output = match command.output() {
        Ok(output) => output,
        Err(error) => {
            eprintln!("[FAIL] xtask red: no se pudo ejecutar cargo test: {error}");
            return ExitCode::from(2);
        }
    };
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&output.stderr));

    match red::evaluate(&combined) {
        red::RedVerdict::Red => {
            println!(
                "[OK] xtask red: {} test(s) RED en {spec_path} (evidencia test-first).",
                spec.tests.len()
            );
            ExitCode::SUCCESS
        }
        red::RedVerdict::AlreadyPassing => {
            eprintln!(
                "[FAIL] xtask red: los tests de {spec_path} ya pasan; no hay evidencia RED \
                 (el spec debería seguir 'planned' solo con tests rojos)"
            );
            ExitCode::from(1)
        }
        red::RedVerdict::Missing => {
            eprintln!(
                "[FAIL] xtask red: no se ejecutó ningún test de {spec_path}; revisa los nombres \
                 `test:` de sus ACs"
            );
            ExitCode::from(2)
        }
    }
}

/// Ejecuta el contrato de trazabilidad y reporta incumplimientos.
fn contract_cmd() -> ExitCode {
    let Some(root) = workspace_root() else {
        eprintln!("[FAIL] xtask contract: no se pudo determinar la raíz del workspace");
        return ExitCode::FAILURE;
    };
    let errors = judge::contract(&root);
    if errors.is_empty() {
        println!("[OK] xtask contract: marcadores bidireccionales y estados consistentes.");
        ExitCode::SUCCESS
    } else {
        eprintln!("[FAIL] xtask contract: {} incumplimientos:", errors.len());
        for error in &errors {
            eprintln!("  - {error}");
        }
        ExitCode::FAILURE
    }
}

/// Ejecuta el juez determinista sobre un diff (fichero o stdin).
///
/// Args:
///     source: Ruta del diff, o `None` para leer stdin.
fn judge_cmd(source: Option<String>) -> ExitCode {
    let diff = match source {
        Some(path) => match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("[FAIL] xtask judge: no se pudo leer {path}: {error}");
                return ExitCode::FAILURE;
            }
        },
        None => {
            use std::io::Read;
            let mut text = String::new();
            if std::io::stdin().read_to_string(&mut text).is_err() {
                eprintln!("[FAIL] xtask judge: no se pudo leer stdin");
                return ExitCode::FAILURE;
            }
            text
        }
    };
    let verdict = judge::judge_diff(&diff);
    println!(
        "[{}] xtask judge: {}",
        if verdict.passes() { "OK" } else { "FAIL" },
        judge::verdict_line(&verdict)
    );
    for finding in &verdict.findings {
        let level = match finding.level {
            judge::Level::Pass => "PASS",
            judge::Level::Warn => "WARN",
            judge::Level::Fail => "FAIL",
        };
        println!("  - [{level}] {}: {}", finding.id, finding.detail);
    }
    if verdict.passes() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Raíz del workspace (dos niveles sobre `crates/xtask`).
fn workspace_root() -> Option<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
}

/// Verifica que cada AC de `specs/*.md` referencia un test existente.
fn trace() -> ExitCode {
    let Some(root) = workspace_root() else {
        eprintln!("[FAIL] xtask trace: no se pudo determinar la raíz del workspace");
        return ExitCode::FAILURE;
    };
    let known_tests = collect_test_names(&root.join("crates"));
    let specs = read_markdown_files(&root.join("specs"));

    let mut total = 0usize;
    let mut missing: Vec<(PathBuf, String)> = Vec::new();
    for spec in &specs {
        let Ok(text) = fs::read_to_string(spec) else {
            continue;
        };
        for name in extract_test_names(&text) {
            total += 1;
            if !known_tests.contains(&name) {
                missing.push((spec.clone(), name));
            }
        }
    }

    if missing.is_empty() {
        println!("[OK] xtask trace: {total} AC trazados a tests existentes.");
        ExitCode::SUCCESS
    } else {
        eprintln!("[FAIL] xtask trace: {} AC sin test:", missing.len());
        for (spec, name) in &missing {
            eprintln!("  - {} -> {name}", spec.display());
        }
        ExitCode::FAILURE
    }
}

/// Extrae los nombres de test declarados en `test: <nombre>` de una spec.
fn extract_test_names(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let index = line.find("test:")?;
            let rest = line[index + "test:".len()..].trim();
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            (!name.is_empty()).then_some(name)
        })
        .collect()
}

/// Lista los `*.md` de un directorio (no recursivo).
fn read_markdown_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .collect()
}

/// Recolecta todos los nombres de función (`fn <name>`) del código Rust.
fn collect_test_names(root: &Path) -> HashSet<String> {
    let mut names = HashSet::new();
    walk(root, &mut |path| {
        if path.extension().is_none_or(|ext| ext != "rs") {
            return;
        }
        let Ok(text) = fs::read_to_string(path) else {
            return;
        };
        for line in text.lines() {
            let Some(position) = line.find("fn ") else {
                continue;
            };
            let name: String = line[position + 3..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() {
                names.insert(name);
            }
        }
    });
    names
}

/// Recorre recursivamente un directorio invocando `visit` por archivo.
fn walk(dir: &Path, visit: &mut impl FnMut(&Path)) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, visit);
        } else {
            visit(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    //! Tests de aceptación de SPEC-0016 (endurecimiento de CI T3 y supply
    //! chain), SPEC-0033 (CI cross-platform + sanitizers), SPEC-0042 (fuzzing
    //! continuo del parser RQL), SPEC-0046 (matriz rápida + macOS en nightly) y
    //! SPEC-0050 (documentación de estado y release: `CHANGELOG.md`, estado del
    //! roadmap y `docs/MVP.md`). Solo `std`: leen los artefactos de
    //! configuración/corpus/documentación como texto y verifican
    //! estructura/secciones (el gate canónico de CI es
    //! `scripts/check_ci_config.py`).

    use super::workspace_root;
    use std::fs;

    /// Lee un archivo relativo a la raíz del workspace.
    fn read_root_file(relative: &str) -> String {
        let root = workspace_root().expect("raíz del workspace");
        let path = root.join(relative);
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("no se pudo leer {relative}: {e}"))
    }

    /// AC-0016-01: el workflow nightly es válido y declara mutation/fuzz/miri.
    #[test]
    // @spec AC-0016-01
    fn test_ac_0016_01_nightly_workflow_is_valid() {
        let yaml = read_root_file(".github/workflows/nightly.yml");
        for trigger in ["schedule:", "workflow_dispatch:"] {
            assert!(
                yaml.contains(trigger),
                "nightly.yml sin trigger '{trigger}'"
            );
        }
        for job in ["mutation:", "fuzz:", "miri:", "loom:"] {
            assert!(yaml.contains(job), "nightly.yml sin job '{job}'");
        }
        assert!(
            yaml.contains("continue-on-error: true"),
            "nightly.yml debe ser alert-only (continue-on-error)"
        );
        assert!(
            yaml.contains("--shard="),
            "nightly.yml debe ejecutar mutation sharded"
        );
        assert!(
            yaml.contains("-max_total_time=300"),
            "nightly.yml debe acotar el fuzzing a 300 s"
        );
        assert!(
            yaml.contains("dtolnay/rust-toolchain@nightly") && yaml.contains("miri"),
            "nightly.yml debe correr miri con el toolchain nightly"
        );
    }

    /// AC-0016-02: la config de cargo-mutants define exclude y toolchain (vía
    /// pin en `rust-toolchain.toml`) sin romper T1 (`deny_unknown_fields`).
    #[test]
    // @spec AC-0016-02
    fn test_ac_0016_02_mutants_config_is_valid() {
        let toml = read_root_file(".cargo/mutants.toml");
        for key in ["exclude_globs", "test_tool", "additional_cargo_test_args"] {
            assert!(toml.contains(key), "mutants.toml sin clave '{key}'");
        }
        assert!(
            toml.contains("toolchain"),
            "mutants.toml debe documentar la política de toolchain"
        );
        // cargo-mutants usa `deny_unknown_fields`: una clave `toolchain` real
        // rompería el parseo. Solo se admite como documentación (comentario).
        for line in toml.lines() {
            let trimmed = line.trim_start();
            assert!(
                !trimmed.starts_with("toolchain") || trimmed.starts_with('#'),
                "mutants.toml declara la clave no soportada 'toolchain'"
            );
        }
    }

    /// AC-0016-03: `deny.toml` declara las 4 secciones requeridas.
    #[test]
    // @spec AC-0016-03
    fn test_ac_0016_03_deny_config_has_required_sections() {
        let toml = read_root_file("deny.toml");
        for section in ["[advisories]", "[licenses]", "[bans]", "[sources]"] {
            assert!(toml.contains(section), "deny.toml sin sección '{section}'");
        }
    }

    /// AC-0033-01: el job `test` de `ci.yml` declara la matriz OS rápida
    /// (ubuntu/windows) y corre en paralelo sin fail-fast. macOS se valida en
    /// `nightly.yml` (job `test-macos`, SPEC-0046).
    #[test]
    // @spec AC-0033-01
    fn test_ac_0033_01_ci_has_os_matrix() {
        let yaml = read_root_file(".github/workflows/ci.yml");
        assert!(
            yaml.contains("matrix:"),
            "ci.yml no declara strategy.matrix"
        );
        assert!(
            yaml.contains("${{ matrix.os }}"),
            "ci.yml no usa runs-on: ${{ matrix.os }}"
        );
        assert!(
            yaml.contains("fail-fast: false"),
            "ci.yml debe usar fail-fast: false para no cancelar evidencia"
        );
        for runner in ["ubuntu-latest", "windows-latest"] {
            assert!(
                yaml.contains(runner),
                "ci.yml no incluye el runner '{runner}' en la matriz OS"
            );
        }
        assert!(
            !yaml.contains("macos-latest"),
            "ci.yml no debe exigir macOS en cada push (SPEC-0046)"
        );
    }

    /// AC-0033-02: `nightly.yml` declara el job `sanitizers` (ASan sobre FFI,
    /// alert-only).
    #[test]
    // @spec AC-0033-02
    fn test_ac_0033_02_nightly_has_sanitizers() {
        let yaml = read_root_file(".github/workflows/nightly.yml");
        assert!(
            yaml.contains("sanitizers:"),
            "nightly.yml no declara el job 'sanitizers'"
        );
        assert!(
            yaml.contains("-Zsanitizer=address"),
            "nightly.yml no habilita AddressSanitizer (RUSTFLAGS)"
        );
        assert!(
            yaml.contains("ruscadb-ffi"),
            "nightly.yml no ejecuta ASan sobre ruscadb-ffi"
        );
        assert!(
            yaml.contains("components: rust-src"),
            "nightly.yml no instala rust-src para sanitizers"
        );
    }

    /// AC-0033-03: `check_ci_config.py` valida la matriz OS y el job
    /// `sanitizers` además de las validaciones previas.
    #[test]
    // @spec AC-0033-03
    fn test_ac_0033_03_check_ci_config_validates_matrix() {
        let script = read_root_file("scripts/check_ci_config.py");
        for needle in [
            "ci.yml",
            "matrix",
            "sanitizers",
            "ubuntu-latest",
            "windows-latest",
            "macos-latest",
        ] {
            assert!(
                script.contains(needle),
                "check_ci_config.py no valida '{needle}'"
            );
        }
    }

    /// AC-0042-01: el target `query_parse` cubre toda la gramática del lenguaje
    /// (referencia a SELECT/WHERE/AND/MATCH/KNN/TRAVERSE/EXPLAIN/ORDER BY/
    /// GROUP BY/LIMIT) e invoca las dos entradas públicas del parser.
    #[test]
    // @spec AC-0042-01
    fn test_ac_0042_01_fuzz_target_covers_grammar() {
        let target = read_root_file("fuzz/fuzz_targets/query_parse.rs");
        for clause in [
            "SELECT", "WHERE", "AND", "MATCH", "KNN", "TRAVERSE", "EXPLAIN", "ORDER BY",
            "GROUP BY", "LIMIT",
        ] {
            assert!(
                target.contains(clause),
                "el target del parser no menciona la cláusula '{clause}'"
            );
        }
        assert!(
            target.contains("parse_statement") && target.contains("parse("),
            "el target debe invocar ruscadb_query::parse_statement y ::parse"
        );
    }

    /// AC-0042-02: el corpus del parser está sembrado con al menos 5 ficheros
    /// versionables bajo `fuzz/corpus/query_parse/`.
    #[test]
    // @spec AC-0042-02
    fn test_ac_0042_02_fuzz_corpus_seeded() {
        let root = workspace_root().expect("raíz del workspace");
        let corpus = root.join("fuzz/corpus/query_parse");
        let count = fs::read_dir(&corpus)
            .unwrap_or_else(|e| panic!("no se pudo leer {}: {e}", corpus.display()))
            .flatten()
            .filter(|entry| entry.path().is_file())
            .count();
        assert!(
            count >= 5,
            "el corpus debe tener >= 5 semillas versionadas, tiene {count}"
        );
    }

    /// AC-0042-03: `nightly.yml` declara el job `fuzz` (alert-only) con la
    /// matriz de targets del parser y el dictionary de RQL para `query_parse`.
    #[test]
    // @spec AC-0042-03
    fn test_ac_0042_03_nightly_fuzz_job() {
        let yaml = read_root_file(".github/workflows/nightly.yml");
        assert!(yaml.contains("fuzz:"), "nightly.yml sin job 'fuzz'");
        assert!(
            yaml.contains("query_parse") && yaml.contains("wal_recover"),
            "nightly.yml: la matriz de fuzz debe incluir query_parse y wal_recover"
        );
        assert!(
            yaml.contains("continue-on-error: true"),
            "el job 'fuzz' debe ser alert-only (continue-on-error: true)"
        );
        assert!(
            yaml.contains("-max_total_time=300"),
            "el job 'fuzz' debe acotar la corrida a 300 s"
        );
        assert!(
            yaml.contains("-dict=query_parse.dict"),
            "el target query_parse debe usar el dictionary de tokens de RQL"
        );
    }

    /// AC-0042-04: el target del parser mantiene el contrato no-panic (sin
    /// `unwrap(`/`expect(` sobre el resultado del parser).
    #[test]
    // @spec AC-0042-04
    fn test_ac_0042_04_fuzz_target_is_panic_free() {
        let target = read_root_file("fuzz/fuzz_targets/query_parse.rs");
        for forbidden in ["unwrap(", "expect("] {
            assert!(
                !target.contains(forbidden),
                "el target del parser no debe contener '{forbidden}' \
                 (contrato no-panic)"
            );
        }
    }

    /// AC-0046-01: la matriz del job `test` de `ci.yml` es rápida
    /// (ubuntu+windows) y no exige macOS en cada push.
    #[test]
    // @spec AC-0046-01
    fn test_ac_0046_01_ci_matrix_fast() {
        let yaml = read_root_file(".github/workflows/ci.yml");
        assert!(
            yaml.contains("matrix:"),
            "ci.yml no declara strategy.matrix"
        );
        for runner in ["ubuntu-latest", "windows-latest"] {
            assert!(
                yaml.contains(runner),
                "ci.yml no incluye el runner '{runner}' en la matriz del job test"
            );
        }
        assert!(
            !yaml.contains("macos-latest"),
            "ci.yml no debe exigir macOS en cada push (SPEC-0046)"
        );
    }

    /// AC-0046-02: `nightly.yml` declara un job que corre los tests en macOS
    /// (schedule, alert-only).
    #[test]
    // @spec AC-0046-02
    fn test_ac_0046_02_nightly_has_macos() {
        let yaml = read_root_file(".github/workflows/nightly.yml");
        assert!(
            yaml.contains("test-macos:"),
            "nightly.yml no declara el job 'test-macos'"
        );
        assert!(
            yaml.contains("runs-on: macos-latest"),
            "nightly.yml no corre ningún job en 'macos-latest'"
        );
        assert!(
            yaml.contains("cargo test --workspace --all-features"),
            "el job de macOS debe ejecutar cargo test --workspace --all-features"
        );
        assert!(
            yaml.contains("continue-on-error: true"),
            "el job de macOS debe ser alert-only (continue-on-error: true)"
        );
    }

    /// AC-0046-03: `check_ci_config.py` valida la matriz rápida (ubuntu +
    /// windows) y el job macOS de nightly.
    #[test]
    // @spec AC-0046-03
    fn test_ac_0046_03_check_ci_config_validates_runners() {
        let script = read_root_file("scripts/check_ci_config.py");
        for needle in [
            "ci.yml",
            "ubuntu-latest",
            "windows-latest",
            "macos-latest",
            "nightly.yml",
        ] {
            assert!(
                script.contains(needle),
                "check_ci_config.py no valida '{needle}'"
            );
        }
    }

    /// AC-0050-01: `CHANGELOG.md` existe en la raíz, sigue el formato Keep a
    /// Changelog (`[Unreleased]` + Added/Changed/Fixed), lista las fases F0–F6
    /// y las specs, y no inventa releases publicadas (`[0.1.0] - no publicado`).
    #[test]
    // @spec AC-0050-01
    fn test_ac_0050_01_changelog_exists() {
        let changelog = read_root_file("CHANGELOG.md");
        assert!(
            changelog.contains("Keep a Changelog"),
            "CHANGELOG.md debe declarar el formato Keep a Changelog"
        );
        for section in ["## [Unreleased]", "### Added", "### Changed", "### Fixed"] {
            assert!(
                changelog.contains(section),
                "CHANGELOG.md sin la sección '{section}'"
            );
        }
        assert!(
            changelog.contains("[0.1.0] - no publicado"),
            "CHANGELOG.md debe declarar [0.1.0] - no publicado (sin inventar releases)"
        );
        for phase in ["F0", "F1", "F2", "F3", "F4", "F5", "F6"] {
            assert!(
                changelog.contains(phase),
                "CHANGELOG.md no menciona la fase '{phase}'"
            );
        }
        assert!(
            changelog.contains("SPEC-"),
            "CHANGELOG.md debe listar las specs implementadas"
        );
    }

    /// AC-0050-02: el roadmap incluye la sección 'Estado de implementación' con
    /// una tabla área/estado/evidencia y documenta el desvío de DataFusion
    /// (ADR-001) como pendiente.
    #[test]
    // @spec AC-0050-02
    fn test_ac_0050_02_roadmap_status() {
        let roadmap = read_root_file("docs/RuscaDB-roadmap.md");
        assert!(
            roadmap.contains("## Estado de implementación"),
            "el roadmap no incluye la sección 'Estado de implementación'"
        );
        assert!(
            roadmap.contains("| Área | Estado | Evidencia"),
            "la sección de estado debe ser una tabla área/estado/evidencia"
        );
        assert!(
            roadmap.contains("DataFusion") && roadmap.contains("ADR-001"),
            "la sección de estado debe documentar el desvío de DataFusion (ADR-001)"
        );
        assert!(
            roadmap.contains("⏳"),
            "la sección de estado debe marcar lo pendiente con ⏳"
        );
    }

    /// AC-0050-03: `docs/MVP.md` documenta las capacidades y límites
    /// actualizados: DML (`INSERT`/`UPDATE`/`DELETE`), `GROUP BY`, `ORDER BY` y
    /// blobs integrados.
    #[test]
    // @spec AC-0050-03
    fn test_ac_0050_03_mvp_updated() {
        let mvp = read_root_file("docs/MVP.md");
        for capability in ["INSERT", "UPDATE", "DELETE", "GROUP BY", "ORDER BY", "blob"] {
            assert!(
                mvp.contains(capability),
                "docs/MVP.md no menciona la capacidad '{capability}'"
            );
        }
    }

    /// AC-0061-01: el contrato exige marcador `@spec` en todo `test_ac_*`
    /// numérico y rechaza marcadores huérfanos (K1/K2 sobre el workspace real).
    #[test]
    // @spec AC-0061-01
    fn test_ac_0061_01_contract_markers_bidirectional() {
        let Some(root) = super::workspace_root() else {
            panic!("sin raíz del workspace");
        };
        let errors = super::judge::contract(&root);
        let marker_errors: Vec<&String> = errors
            .iter()
            .filter(|e| e.starts_with("K1") || e.starts_with("K2"))
            .collect();
        assert!(
            marker_errors.is_empty(),
            "incumplimientos K1/K2: {marker_errors:?}"
        );
    }

    /// AC-0061-02: toda spec `implemented` tiene sus AC trazados (K3 real).
    #[test]
    // @spec AC-0061-02
    fn test_ac_0061_02_implemented_specs_fully_traced() {
        let Some(root) = super::workspace_root() else {
            panic!("sin raíz del workspace");
        };
        let errors = super::judge::contract(&root);
        let state_errors: Vec<&String> = errors.iter().filter(|e| e.starts_with("K3")).collect();
        assert!(
            state_errors.is_empty(),
            "specs implemented sin trazar: {state_errors:?}"
        );
    }

    /// AC-0061-05: `ci.yml` declara el job `mutation-diff` (solo PR,
    /// `--in-diff`, gate con `--min-score 70`) y `check_ci_config.py` lo
    /// valida (FR-0061-05).
    #[test]
    // @spec AC-0061-05
    fn test_ac_0061_05_mutation_diff_job() {
        let ci = read_root_file(".github/workflows/ci.yml");
        for needle in [
            "mutation-diff:",
            "github.event_name == 'pull_request'",
            "--in-diff",
            "mutation_diff_gate.py",
            "--min-score 70",
        ] {
            assert!(
                ci.contains(needle),
                "ci.yml sin el cableado mutation-diff ('{needle}')"
            );
        }
        let guard = read_root_file("scripts/check_ci_config.py");
        assert!(
            guard.contains("check_mutation_diff_job"),
            "check_ci_config.py no valida el job mutation-diff"
        );
        let script = read_root_file("scripts/mutation_diff_gate.py");
        assert!(
            script.contains("min-score") && script.contains("min_score"),
            "mutation_diff_gate.py sin umbral configurable"
        );
    }

    /// AC-0061-06: `ci.yml` declara el job `coverage` (llvm-cov + lcov +
    /// gate 80/70 del core) y `check_ci_config.py` lo valida (FR-0061-06).
    #[test]
    // @spec AC-0061-06
    fn test_ac_0061_06_coverage_job() {
        let ci = read_root_file(".github/workflows/ci.yml");
        for needle in [
            "coverage:",
            "cargo llvm-cov",
            "--lcov",
            "coverage_gate.py",
            "--min-line 80 --min-branch 70",
        ] {
            assert!(
                ci.contains(needle),
                "ci.yml sin el cableado coverage ('{needle}')"
            );
        }
        let guard = read_root_file("scripts/check_ci_config.py");
        assert!(
            guard.contains("check_coverage_job"),
            "check_ci_config.py no valida el job coverage"
        );
        let script = read_root_file("scripts/coverage_gate.py");
        assert!(
            script.contains("min-line") && script.contains("min_line"),
            "coverage_gate.py sin umbrales configurables"
        );
    }

    /// AC-0196-01: el script Python ejecuta el fixture con hash canónico y CI
    /// lo exige junto al tamper gate (SPEC-0196).
    #[test]
    // @spec AC-0196-01
    fn test_ac_0196_01_python_conformance() {
        let script = read_root_file("bindings/python/conformance.py");
        for needle in ["canonical_rows", "sha256", "--tamper", "ruscadb.execute"] {
            assert!(
                script.contains(needle),
                "conformance.py sin '{needle}' (contrato canónico)"
            );
        }
        let ci = read_root_file(".github/workflows/ci.yml");
        assert!(
            ci.contains("python bindings/python/conformance.py"),
            "ci.yml no ejecuta la conformance de Python"
        );
        assert!(
            ci.contains("python bindings/python/conformance.py --tamper"),
            "ci.yml no ejecuta el tamper gate de Python"
        );
    }

    /// AC-0196-02: el script Node ejecuta el fixture con hash canónico y CI lo
    /// exige junto al tamper gate (SPEC-0196).
    #[test]
    // @spec AC-0196-02
    fn test_ac_0196_02_node_conformance() {
        let script = read_root_file("bindings/node/conformance.js");
        for needle in ["canonicalRows", "createHash('sha256')", "--tamper"] {
            assert!(
                script.contains(needle),
                "conformance.js sin '{needle}' (contrato canónico)"
            );
        }
        let ci = read_root_file(".github/workflows/ci.yml");
        assert!(
            ci.contains("node bindings/node/conformance.js"),
            "ci.yml no ejecuta la conformance de Node"
        );
        assert!(
            ci.contains("node bindings/node/conformance.js --tamper"),
            "ci.yml no ejecuta el tamper gate de Node"
        );
    }

    /// AC-0198-04: el comando `bench-gate` está cableado en la CLI y rechaza
    /// argumentos incompletos (SPEC-0198).
    #[test]
    // @spec AC-0198-04
    fn test_ac_0198_04_bench_gate_wired() {
        let source = read_root_file("crates/xtask/src/main.rs");
        assert!(
            source.contains("\"bench-gate\" => bench_gate_cmd"),
            "main.rs no despacha 'bench-gate'"
        );
        assert!(
            source.contains("--max-qps-drop") && source.contains("--max-p95-increase"),
            "main.rs no expone los umbrales del gate"
        );
    }

    /// Los umbrales del `bench-gate` se validan al parsear: NaN, infinito,
    /// negativos o > 100 se rechazan en vez de desactivar el gate.
    #[test]
    fn bench_gate_pct_parser_rejects_invalid() {
        for raw in ["NaN", "inf", "-1", "101", "abc"] {
            assert!(
                super::parse_pct(Some(&raw.to_string())).is_none(),
                "'{raw}' aceptado como umbral"
            );
        }
        for raw in ["0", "5", "100"] {
            assert!(
                super::parse_pct(Some(&raw.to_string())).is_some(),
                "'{raw}' rechazado como umbral"
            );
        }
    }

    /// AC-0198-06: un JSON de benchmarks desmesurado se rechaza antes de
    /// cargarlo en memoria.
    #[test]
    // @spec AC-0198-06
    fn test_ac_0198_06_bench_gate_json_limit() {
        let oversized = tempfile::NamedTempFile::new().expect("tmp");
        oversized.as_file().set_len(32).expect("len");
        let error = super::read_json_with_limit(oversized.path(), 8).expect_err("grande");
        assert!(error.contains("demasiado grande"), "{error}");

        let valid = tempfile::NamedTempFile::new().expect("tmp");
        fs::write(valid.path(), "{\"benchmarks\":[]}").expect("write");
        assert!(super::read_json_with_limit(valid.path(), 1024).is_ok());
    }

    /// AC-0196-06: los wrappers ofrecen gestión de recursos y la conformance
    /// los ejercita (cierre garantizado).
    #[test]
    // @spec AC-0196-06
    fn test_ac_0196_06_binding_resource_management() {
        let python = read_root_file("bindings/python/ruscadb.py");
        assert!(
            python.contains("def open_database") && python.contains("@contextmanager"),
            "ruscadb.py sin open_database contextmanager"
        );
        let python_conformance = read_root_file("bindings/python/conformance.py");
        assert!(
            python_conformance.contains("with ruscadb.open_database"),
            "conformance.py no usa open_database"
        );
        let node = read_root_file("bindings/node/ruscadb.js");
        assert!(
            node.contains("function withDatabase") && node.contains("api.close(handle)"),
            "ruscadb.js sin withDatabase con cierre"
        );
        let node_conformance = read_root_file("bindings/node/conformance.js");
        assert!(
            node_conformance.contains("ruscadb.withDatabase"),
            "conformance.js no usa withDatabase"
        );
    }

    /// AC-0192-06: guard de disco previo a compilar.
    #[test]
    // @spec AC-0192-06
    fn test_ac_0192_06_disk_guard() {
        let script = read_root_file("scripts/check_disk.py");
        for needle in ["disk_usage", "--min-free-gb", "--json", "cargo xtask gc"] {
            assert!(script.contains(needle), "check_disk.py sin '{needle}'");
        }
    }
}
