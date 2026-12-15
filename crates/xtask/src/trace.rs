//! `trace`: trazabilidad SDD (SPEC-0016): cada `test:` declarado por una spec
//! `implemented` debe existir como `fn` en el workspace.
//!
//! Las specs `proposed` (o cualquier estado distinto de `implemented`) pueden
//! declarar tests planificados (`test_ac_XXXX_NN_*`) que aun no existen; no
//! cuentan como AC trazado hasta que la spec pasa a `implemented`.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Verifica la trazabilidad de specs implementadas contra los `fn` del codigo.
///
/// Args:
///     root: Raiz del workspace.
///
/// Returns:
///     Numero de ACs implementadas trazados a tests existentes.
///
/// Errors:
///     Lista de `(spec, test)` sin implementar.
fn verify(root: &Path) -> Result<usize, Vec<(PathBuf, String)>> {
    let known_tests = collect_test_names(&root.join("crates"));
    let specs = read_markdown_files(&root.join("specs"));

    let mut total = 0usize;
    let mut missing: Vec<(PathBuf, String)> = Vec::new();
    for spec in &specs {
        let Ok(text) = fs::read_to_string(spec) else {
            continue;
        };
        let Some(header) = crate::guards::frontmatter(&text) else {
            continue;
        };
        if crate::guards::field(&header, "status") != "implemented" {
            continue;
        }
        for name in extract_test_names(&text) {
            total += 1;
            if !known_tests.contains(&name) {
                missing.push((spec.clone(), name));
            }
        }
    }
    if missing.is_empty() {
        Ok(total)
    } else {
        Err(missing)
    }
}

/// Ejecuta el gate de trazabilidad.
///
/// Returns:
///     Codigo de salida 0 si todo AC implementado tiene test; 1 si falta.
pub fn run() -> ExitCode {
    let Some(root) = crate::workspace_root() else {
        eprintln!("[FAIL] xtask trace: no se pudo determinar la raiz del workspace");
        return ExitCode::FAILURE;
    };
    match verify(&root) {
        Ok(total) => {
            println!("[OK] xtask trace: {total} AC trazados a tests existentes.");
            ExitCode::SUCCESS
        }
        Err(missing) => {
            eprintln!("[FAIL] xtask trace: {} AC sin test:", missing.len());
            for (spec, name) in &missing {
                eprintln!("  - {} -> {name}", spec.display());
            }
            ExitCode::FAILURE
        }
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

/// Recolecta todos los nombres de funcion (`fn <name>`) del codigo Rust.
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
    //! Tests del gate de trazabilidad con specs propuestas e implementadas.

    use super::verify;
    use std::fs;
    use tempfile::tempdir;

    /// Una spec `proposed` con tests planificados no bloquea el gate; una
    /// `implemented` sin funcion si falla.
    #[test]
    fn trace_only_enforces_implemented_specs() {
        let dir = match tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("tempdir: {error}"),
        };
        let root = dir.path();
        if let Err(error) = fs::create_dir_all(root.join("specs")) {
            panic!("specs: {error}");
        }
        if let Err(error) = fs::create_dir_all(root.join("crates/demo/src")) {
            panic!("crates: {error}");
        }
        let src = "pub fn demo_ok_fn() {}\n";
        if let Err(error) = fs::write(root.join("crates/demo/src/lib.rs"), src) {
            panic!("lib: {error}");
        }
        let implemented = "---\nid: SPEC-9001\nfeature: demo\nstatus: implemented\nmaturity: real\n---\n\n- id: AC-9001-01\n  test: demo_ok_fn\n";
        if let Err(error) = fs::write(root.join("specs/demo.md"), implemented) {
            panic!("spec implementada: {error}");
        }
        let proposed = "---\nid: SPEC-9002\nfeature: futura\nstatus: proposed\nmaturity: placeholder\n---\n\n- id: AC-9002-01\n  test: test_planificado_fn\n";
        if let Err(error) = fs::write(root.join("specs/futura.md"), proposed) {
            panic!("spec propuesta: {error}");
        }
        match verify(root) {
            Ok(total) => assert_eq!(total, 1, "solo cuenta la spec implementada"),
            Err(missing) => panic!("no debia fallar: {missing:?}"),
        }
        // Si la implementada referencia un test inexistente, falla.
        let broken = "---\nid: SPEC-9001\nfeature: demo\nstatus: implemented\nmaturity: real\n---\n\n- id: AC-9001-01\n  test: test_roto_fn\n";
        if let Err(error) = fs::write(root.join("specs/demo.md"), broken) {
            panic!("spec rota: {error}");
        }
        match verify(root) {
            Err(missing) => assert_eq!(missing.len(), 1),
            Ok(total) => panic!("debia fallar, devolvio {total}"),
        }
    }
}
