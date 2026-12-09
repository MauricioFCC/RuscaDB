//! Prueba de proceso para `cargo xtask how` (SPEC-0227).
//!
//! El comando lee el workspace real (su raiz se resuelve en tiempo de
//! compilacion), asi que el caso de crate desconocida es seguro: no toca la
//! base de datos ni escribe archivos.

use std::process::Command;

/// AC-0227-03: crate no declarada -> error accionable y codigo de salida 2.
#[test]
// @spec AC-0227-03
fn test_ac_0227_03_how_unknown_crate_exit_code() {
    let output = match Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("how")
        .arg("crate-que-no-existe")
        .output()
    {
        Ok(output) => output,
        Err(error) => panic!("no se pudo ejecutar xtask how: {error}"),
    };
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "stderr: {stderr}");
    assert!(
        stderr.contains("crate-que-no-existe"),
        "el error no nombra la crate: {stderr}"
    );
    assert!(
        stderr.contains("architecture.toml"),
        "el error no dice donde declararla: {stderr}"
    );
}
