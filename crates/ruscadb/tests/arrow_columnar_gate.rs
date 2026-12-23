//! Gate de feature de Arrow IPC (SPEC-0253 AC-03).
//!
//! Verifica que la exportación a Arrow IPC esté condicionada a la feature
//! `arrow-columnar` y que la dependencia `arrow` sea opcional.

use std::fs;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// AC-0253-03: sin la feature no se exponen símbolos de exportación Arrow.
#[test]
// @spec AC-0253-03
fn test_ac_0253_03_export_gated_without_arrow() {
    let manifest = fs::read_to_string(root().join("Cargo.toml")).expect("Cargo.toml");
    assert!(
        manifest.contains("arrow = { version = \"60\", optional = true }"),
        "la dependencia arrow debe seguir siendo opcional"
    );
    assert!(
        manifest.contains("arrow-columnar = [\"dep:arrow\"]"),
        "la feature arrow-columnar debe activar arrow de forma explícita"
    );
    let source =
        fs::read_to_string(root().join("src/arrow_columnar.rs")).expect("arrow_columnar.rs");
    let export_pos = source
        .find("pub fn export_arrow_ipc")
        .expect("export_arrow_ipc no encontrado");
    let prefix = &source[..export_pos];
    let last_cfg = prefix
        .rfind("#[cfg(feature = \"arrow-columnar\")]")
        .expect("export_arrow_ipc debe estar gated por arrow-columnar");
    assert!(
        prefix[last_cfg..].matches("impl ").count() <= 4,
        "el bloque de exportación debe vivir bajo cfg(feature = arrow-columnar)"
    );
    let lib = fs::read_to_string(root().join("src/lib.rs")).expect("lib.rs");
    assert!(
        lib.contains("#[cfg(feature = \"arrow-columnar\")]"),
        "lib.rs debe mantener el módulo Arrow bajo cfg(feature)"
    );
}
