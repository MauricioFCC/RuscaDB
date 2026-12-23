//! Ratchet de duplicacion por bloques de lineas (SPEC-0263).
//!
//! Normaliza las lineas de produccion (sin comentarios, strings ni tests),
//! busca ventanas identicas de `WINDOW` lineas consecutivas y agrupa las
//! coincidencias maximas por par de ficheros. El baseline
//! `duplication-baseline.txt` congela el total de lineas duplicadas por par y
//! solo baja: un par nuevo o unn crecimiento falla incluso con `--update`.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use crate::source::collect_sources;

/// Baseline versionado (`ruta_a::ruta_b|lineas_duplicadas`).
const DUPLICATION_BASELINE: &str = "duplication-baseline.txt";
/// Cabecera del baseline.
const DUPLICATION_HEADER: &str = "# Ratchet de duplicacion (SPEC-0263): solo baja; regenera con `cargo xtask check-duplication --update`.\n\
     # Formato: ruta_a::ruta_b|lineas_duplicadas_totales.\n";
/// Minimo de lineas normalizadas consecutivas para considerar un bloque duplicado.
const WINDOW: usize = 12;

/// Linea normalizada de produccion con su numero de linea original.
#[derive(Debug, Clone, PartialEq, Eq)]
struct NormLine {
    line: usize,
    text: String,
}

/// Fichero con sus lineas normalizadas.
struct FileLines {
    relative: String,
    lines: Vec<NormLine>,
}

/// Bloque duplicado detectado entre dos ficheros.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DuplicatePair {
    lines: usize,
    occurrences: Vec<(String, usize, usize)>,
}

/// Entrada CLI: `cargo xtask check-duplication [--update]`.
///
/// Args:
///     args: Argumentos tras el subcomando.
///
/// Returns:
///     `0` si no hay duplicacion sobre presupuesto; `1` si falla; `2` si el uso
///     es invalido o no se puede leer una fuente.
pub fn run(args: Vec<String>) -> ExitCode {
    let mut update = false;
    for arg in args {
        match arg.as_str() {
            "--update" => update = true,
            other => {
                eprintln!(
                    "uso: cargo xtask check-duplication [--update] (argumento desconocido: {other})"
                );
                return ExitCode::from(2);
            }
        }
    }
    let Some(root) = crate::workspace_root() else {
        eprintln!("[FAIL] xtask check-duplication: no se pudo determinar la raiz del workspace");
        return ExitCode::from(2);
    };
    match check_duplication(&root, update) {
        Ok(()) => ExitCode::SUCCESS,
        Err(detail) => {
            eprintln!("[FAIL] {detail}");
            ExitCode::FAILURE
        }
    }
}

/// Ejecuta el ratchet de duplicacion sobre el workspace.
///
/// Args:
///     root: Raiz del workspace.
///     update: Si es `true`, reescribe el baseline solo si no hay regresiones.
///
/// Returns:
///     `Ok(())` si cada par de ficheros con duplicacion cabe en su presupuesto.
///
/// Errors:
///     Texto accionable con par de ficheros, lineas y presupuesto.
pub(crate) fn check_duplication(root: &Path, update: bool) -> Result<(), String> {
    let measured = measure_duplicates(root)?;
    let baseline_path = root.join(DUPLICATION_BASELINE);
    let previous = read_baseline(&baseline_path)?;

    if update && !baseline_path.exists() {
        write_baseline(&baseline_path, &measured)?;
        println!(
            "[OK] check_duplication: baseline inicial con {} pares duplicados (ventana {} lineas).",
            measured.len(),
            WINDOW
        );
        return Ok(());
    }

    let errors = collect_regressions(&measured, &previous);
    if !errors.is_empty() {
        return Err(errors.join("\n  - "));
    }
    if update {
        write_baseline(&baseline_path, &measured)?;
        println!(
            "[OK] check_duplication: baseline rebajado ({} pares duplicados).",
            measured.len()
        );
        return Ok(());
    }
    println!(
        "[OK] check_duplication: {} pares duplicados dentro de presupuesto (ventana {} lineas).",
        measured.len(),
        WINDOW
    );
    Ok(())
}

/// Compara lo medido contra el baseline y devuelve los errores accionables.
fn collect_regressions(
    measured: &BTreeMap<String, DuplicatePair>,
    previous: &BTreeMap<String, usize>,
) -> Vec<String> {
    let mut errors = Vec::new();
    for (key, pair) in measured {
        match previous.get(key) {
            None => errors.push(format!(
                "duplicado nuevo: {key} ({} lineas en {:?}); extrae helper o reutiliza",
                pair.lines, pair.occurrences
            )),
            Some(budget) if pair.lines > *budget => errors.push(format!(
                "{key}: {} lineas duplicadas > presupuesto {budget} (extrae helper o reutiliza)",
                pair.lines
            )),
            Some(_) => {}
        }
    }
    errors
}

/// Carga las fuentes de produccion y agrupa bloques duplicados por par.
fn measure_duplicates(root: &Path) -> Result<BTreeMap<String, DuplicatePair>, String> {
    let sources = collect_sources(root)?;
    let files: Vec<FileLines> = sources
        .iter()
        .map(|source| FileLines {
            relative: source.relative.clone(),
            lines: normalized_lines(&source.production),
        })
        .collect();
    let windows = collect_windows(&files);
    let blocks = maximal_blocks(&files, &windows);
    let mut pairs: BTreeMap<String, DuplicatePair> = BTreeMap::new();
    for ((file_a, start_a, file_b, start_b), length) in blocks {
        let key = format!("{}::{}", files[file_a].relative, files[file_b].relative);
        let entry = pairs.entry(key).or_insert_with(|| DuplicatePair {
            lines: 0,
            occurrences: Vec::new(),
        });
        entry.lines += length;
        entry.occurrences.push((
            files[file_a].relative.clone(),
            files[file_a].lines[start_a].line,
            files[file_a].lines[start_a + length - 1].line,
        ));
        entry.occurrences.push((
            files[file_b].relative.clone(),
            files[file_b].lines[start_b].line,
            files[file_b].lines[start_b + length - 1].line,
        ));
    }
    Ok(pairs)
}

/// Normaliza las lineas de produccion (colapsa espacios y descarta ruido).
fn normalized_lines(production: &str) -> Vec<NormLine> {
    production
        .lines()
        .enumerate()
        .filter_map(|(index, raw)| {
            let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.len() < 6 || is_trivial(&text) {
                return None;
            }
            Some(NormLine {
                line: index + 1,
                text,
            })
        })
        .collect()
}

/// `true` si la linea solo contiene signos de puntuacion/llaves.
fn is_trivial(text: &str) -> bool {
    text.trim_matches(|ch: char| {
        matches!(
            ch,
            '{' | '}' | '(' | ')' | '[' | ']' | ';' | ',' | ':' | '&' | '*'
        )
    })
    .is_empty()
}

/// Agrupa las ventanas de `WINDOW` lineas por hash FNV-1a determinista.
fn collect_windows(files: &[FileLines]) -> BTreeMap<u64, Vec<(usize, usize)>> {
    let mut windows: BTreeMap<u64, Vec<(usize, usize)>> = BTreeMap::new();
    for (file_index, file) in files.iter().enumerate() {
        if file.lines.len() < WINDOW {
            continue;
        }
        for start in 0..=file.lines.len() - WINDOW {
            let hash = fnv1a(&file.lines[start..start + WINDOW]);
            windows.entry(hash).or_default().push((file_index, start));
        }
    }
    windows
}

/// Hash FNV-1a 64-bit estable sobre el texto normalizado del bloque.
fn fnv1a(lines: &[NormLine]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for line in lines {
        for byte in line.text.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash ^= u64::from(b'\n');
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Extiende cada coincidencia a su bloque maximo no solapado.
fn maximal_blocks(
    files: &[FileLines],
    windows: &BTreeMap<u64, Vec<(usize, usize)>>,
) -> BTreeMap<(usize, usize, usize, usize), usize> {
    let mut blocks: BTreeMap<(usize, usize, usize, usize), usize> = BTreeMap::new();
    for occurrences in windows.values() {
        if occurrences.len() < 2 {
            continue;
        }
        for left in 0..occurrences.len() {
            for right in left + 1..occurrences.len() {
                let (file_a, start_a) = occurrences[left];
                let (file_b, start_b) = occurrences[right];
                extend_pair(files, (file_a, start_a), (file_b, start_b), &mut blocks);
            }
        }
    }
    blocks
}

/// Calcula la extension maxima de un par de inicios y la registra si es valida.
fn extend_pair(
    files: &[FileLines],
    (file_a, mut start_a): (usize, usize),
    (file_b, mut start_b): (usize, usize),
    blocks: &mut BTreeMap<(usize, usize, usize, usize), usize>,
) {
    let len_a = files[file_a].lines.len();
    let len_b = files[file_b].lines.len();
    while start_a > 0
        && start_b > 0
        && files[file_a].lines[start_a - 1].text == files[file_b].lines[start_b - 1].text
    {
        start_a -= 1;
        start_b -= 1;
    }
    let mut length = WINDOW;
    while start_a + length < len_a
        && start_b + length < len_b
        && files[file_a].lines[start_a + length].text == files[file_b].lines[start_b + length].text
    {
        length += 1;
    }
    if file_a == file_b && length > start_b.saturating_sub(start_a) {
        return;
    }
    let key = (file_a, start_a, file_b, start_b);
    let entry = blocks.entry(key).or_insert(0);
    if length > *entry {
        *entry = length;
    }
}

/// Lee `duplication-baseline.txt` (`par|lineas`).
fn read_baseline(path: &Path) -> Result<BTreeMap<String, usize>, String> {
    let mut budgets = BTreeMap::new();
    if !path.exists() {
        return Ok(budgets);
    }
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.rsplit_once('|') else {
            return Err(format!(
                "{}:{}: linea invalida (formato par|lineas)",
                path.display(),
                index + 1
            ));
        };
        let lines = value.trim().parse::<usize>().map_err(|_| {
            format!(
                "{}:{}: lineas invalidas '{}'",
                path.display(),
                index + 1,
                value.trim()
            )
        })?;
        budgets.insert(key.trim().to_string(), lines);
    }
    Ok(budgets)
}

/// Reescribe el baseline de forma determinista (pares ordenados).
fn write_baseline(path: &Path, measured: &BTreeMap<String, DuplicatePair>) -> Result<(), String> {
    let mut text = String::from(DUPLICATION_HEADER);
    for (key, pair) in measured {
        text.push_str(&format!("{key}|{}\n", pair.lines));
    }
    fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Escribe un fichero creando directorios.
    fn write_file(root: &Path, relative: &str, body: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().expect("padre")).expect("dirs");
        fs::write(path, body).expect("fichero");
    }

    /// Bloque de 13 lineas normalizadas (14 si `extra`).
    fn block(extra: bool) -> String {
        let mut text = String::from("fn duplicated() {\n");
        for index in 0..10 {
            text.push_str(&format!("    let value_{index} = compute({index});\n"));
        }
        text.push_str("    router(shared);\n");
        if extra {
            text.push_str("    finalize();\n");
        }
        text.push_str("}\n");
        text
    }

    /// AC-0263-02: detecta bloques duplicados, congela por par, bloquea
    /// crecimiento/par nuevo y `--update` solo baja/poda; ignora tests.
    #[test] // @spec AC-0263-02
    fn test_ac_0263_02_duplication_ratchet() {
        let dir = tempfile::tempdir().expect("temporal");
        let root = dir.path();
        write_file(root, "crates/demo/src/a.rs", &block(false));
        write_file(root, "crates/demo/src/b.rs", &block(false));
        let error = check_duplication(root, false).expect_err("sin baseline falla");
        assert!(error.contains("duplicado nuevo"), "{error}");
        check_duplication(root, true).expect("baseline inicial");
        let baseline = fs::read_to_string(root.join(DUPLICATION_BASELINE)).expect("baseline");
        assert!(
            baseline.contains("crates/demo/src/a.rs::crates/demo/src/b.rs|12"),
            "{baseline}"
        );
        check_duplication(root, false).expect("dentro de presupuesto");

        write_file(root, "crates/demo/src/a.rs", &block(true));
        write_file(root, "crates/demo/src/b.rs", &block(true));
        let error = check_duplication(root, false).expect_err("crecimiento falla");
        assert!(error.contains("presupuesto"), "{error}");
        check_duplication(root, true).expect_err("update no sube");

        write_file(root, "crates/demo/src/a.rs", "fn short() { let a = 1; }\n");
        write_file(root, "crates/demo/src/b.rs", "fn short() { let b = 2; }\n");
        check_duplication(root, true).expect("update poda al desaparecer el bloque");
        let baseline = fs::read_to_string(root.join(DUPLICATION_BASELINE)).expect("baseline");
        assert!(!baseline.contains("crates/demo/src/a.rs::"), "{baseline}");

        write_file(root, "crates/demo/src/c.rs", &block(false));
        write_file(root, "crates/demo/src/d.rs", &block(false));
        let error = check_duplication(root, true).expect_err("par nuevo no se auto-inscribe");
        assert!(error.contains("duplicado nuevo"), "{error}");
        assert!(error.contains("c.rs::crates/demo/src/d.rs"), "{error}");

        let test_root = tempfile::tempdir().expect("temporal");
        let test_block = format!("#[cfg(test)]\nmod tests {{\n{}}}\n", block(false));
        write_file(test_root.path(), "crates/demo/src/a.rs", &test_block);
        write_file(test_root.path(), "crates/demo/src/b.rs", &test_block);
        check_duplication(test_root.path(), false).expect("tests enmascarados");
    }
}
