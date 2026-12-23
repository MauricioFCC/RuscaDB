//! Guard de higiene de codigo de produccion (SPEC-0262).
//!
//! Prohibe `unwrap()`, `expect(`, `panic!`, `todo!`, `unimplemented!` y
//! `dbg!` fuera de `#[cfg(test)]` y de los ficheros de tests. El fuente se
//! sanea antes de buscar, de modo que comentarios y strings no generan falsos
//! positivos.

use std::path::Path;

use crate::source::collect_sources;

/// Marcadores prohibidos en produccion: `(patron, etiqueta)`.
const FORBIDDEN: &[(&str, &str)] = &[
    (".unwrap()", "unwrap"),
    (".expect(", "expect"),
    ("panic!(", "panic!"),
    ("todo!(", "todo!"),
    ("unimplemented!(", "unimplemented!"),
    ("dbg!(", "dbg!"),
];

/// Verifica que el codigo de produccion no use marcadores prohibidos.
///
/// Args:
///     root: Raiz del workspace.
///
/// Returns:
///     `Ok(())` si no hay hits; `Err` con `ruta:linea` por cada hit.
///
/// Errors:
///     Texto accionable con todos los hits de produccion encontrados.
pub(crate) fn check_hygiene(root: &Path) -> Result<(), String> {
    let sources = collect_sources(root)?;
    let mut hits = Vec::new();
    for source in &sources {
        for (index, line) in source.production.lines().enumerate() {
            for (needle, label) in FORBIDDEN {
                if line.contains(needle) {
                    hits.push(format!(
                        "{}:{}: `{}` en produccion (usa Result/error tipado o muevelo a #[cfg(test)])",
                        source.relative,
                        index + 1,
                        label
                    ));
                }
            }
        }
    }
    if hits.is_empty() {
        println!(
            "[OK] check_hygiene: 0 marcadores prohibidos en produccion ({} ficheros).",
            sources.len()
        );
        Ok(())
    } else {
        Err(hits.join("\n  - "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// Escribe un fichero creando sus directorios.
    fn write_file(root: &Path, relative: &str, body: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().expect("padre")).expect("crear directorios");
        fs::write(path, body).expect("escribir fichero");
    }

    /// AC-0262-03: detecta marcadores en produccion con archivo:linea e ignora
    /// tests, comentarios y strings.
    #[test] // @spec AC-0262-03
    fn test_ac_0262_03_hygiene_guard() {
        let dir = tempfile::tempdir().expect("temporal");
        let root = dir.path();
        write_file(
            root,
            "crates/demo/src/lib.rs",
            r#"fn prod() {
    let a = x.unwrap();
    let b = x.expect("b");
    panic!("boom");
    todo!();
    unimplemented!("x");
    dbg!(a);
    // .unwrap() en comentario
    let s = ".unwrap()";
}

#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        let _ = x.unwrap();
        let _ = x.expect("ok");
        panic!("test");
        dbg!(1);
    }
}
"#,
        );
        let error = check_hygiene(root).expect_err("produccion sucia debe fallar");
        for marker in [
            "unwrap",
            "expect",
            "panic!",
            "todo!",
            "unimplemented!",
            "dbg!",
        ] {
            assert!(error.contains(marker), "falta marcador {marker}: {error}");
        }
        assert!(error.contains("crates/demo/src/lib.rs:2"), "{error}");
        assert!(error.contains("crates/demo/src/lib.rs:7"), "{error}");
        assert!(
            !error.contains("crates/demo/src/lib.rs:15"),
            "no debe reportar el test: {error}"
        );

        write_file(
            root,
            "crates/demo/src/lib.rs",
            r#"fn prod() {
    let text = ".unwrap()";
    // panic!("comentario")
}

#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        let _ = x.unwrap();
        let _ = x.expect("ok");
        panic!("test");
    }
}
"#,
        );
        check_hygiene(root).expect("produccion limpia con tests sucios debe pasar");
    }
}
