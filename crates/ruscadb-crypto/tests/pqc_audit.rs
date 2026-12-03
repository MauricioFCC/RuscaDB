//! Tests de aceptación de evidencia PQC (SPEC-0221).

#![allow(clippy::expect_used)]

use ruscadb_crypto::audit_report;
#[cfg(not(feature = "post-quantum"))]
use ruscadb_crypto::post_quantum_enabled;

#[test] // @spec AC-0221-01
fn test_ac_0221_01_pqc_audit_report() {
    let report = audit_report();
    for section in [
        "# Auditoría PQC",
        "## Alcance",
        "## Modelo de amenazas",
        "## Checks locales",
        "## Hallazgos",
        "## Decisión",
    ] {
        assert!(report.contains(section), "falta sección: {section}");
    }
    assert!(report.contains("ML-KEM-768"));
    assert!(report.contains("auditoría independiente pendiente"));
}

#[test] // @spec AC-0221-02
fn test_ac_0221_02_pqc_remediation() {
    let report = audit_report();
    assert!(report.contains("0 críticos/altos abiertos"));
    assert!(report.contains("KAT/ACVP"));
    assert!(report.contains("zeroize"));
}

#[cfg(not(feature = "post-quantum"))]
#[test] // @spec AC-0221-03
fn test_ac_0221_03_pqc_off_by_default() {
    assert!(
        !post_quantum_enabled(),
        "PQC no debe estar activo por defecto"
    );
}
