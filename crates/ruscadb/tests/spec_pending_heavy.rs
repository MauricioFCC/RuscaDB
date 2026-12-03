//! SPEC-0215..0221 (proposed) — stubs de trazabilidad para gaps pesados.
//!
//! Cuerpos vacios e ignorados: describen el contrato sin simular una
//! implementacion. Al implementar cada spec se activan y completan.
//! SPEC-0217 (cursores) ya esta implementada en `tests/cursor.rs`.

#[test] // @spec AC-0215-01
#[ignore = "SPEC-0215 proposed: WASM prepared"]
fn test_ac_0215_01_wasm_prepared_roundtrip() {}

#[test] // @spec AC-0215-02
#[ignore = "SPEC-0215 proposed: WASM prepared"]
fn test_ac_0215_02_wasm_prepared_errors() {}

#[test] // @spec AC-0215-03
#[ignore = "SPEC-0215 proposed: WASM prepared"]
fn test_ac_0215_03_wasm_prepared_lru() {}

#[test] // @spec AC-0215-04
#[ignore = "SPEC-0215 proposed: WASM prepared"]
fn test_ac_0215_04_wasm_conformance() {}

#[test] // @spec AC-0218-01
#[ignore = "SPEC-0218 proposed: spill hash join"]
fn test_ac_0218_01_spill_equivalence() {}

#[test] // @spec AC-0218-02
#[ignore = "SPEC-0218 proposed: spill hash join"]
fn test_ac_0218_02_spill_cleanup() {}

#[test] // @spec AC-0218-03
#[ignore = "SPEC-0218 proposed: spill hash join"]
fn test_ac_0218_03_spill_outer_join() {}

#[test] // @spec AC-0218-04
#[ignore = "SPEC-0218 proposed: spill hash join"]
fn test_ac_0218_04_spill_skew() {}

#[test] // @spec AC-0219-01
#[ignore = "SPEC-0219 proposed: Arrow Flight"]
fn test_ac_0219_01_flight_roundtrip() {}

#[test] // @spec AC-0219-02
#[ignore = "SPEC-0219 proposed: Arrow Flight"]
fn test_ac_0219_02_flight_tls_fail_closed() {}

#[test] // @spec AC-0219-03
#[ignore = "SPEC-0219 proposed: Arrow Flight"]
fn test_ac_0219_03_flight_prepared() {}

#[test] // @spec AC-0219-04
#[ignore = "SPEC-0219 proposed: Arrow Flight"]
fn test_ac_0219_04_flight_batch_limit() {}

#[test] // @spec AC-0220-01
#[ignore = "SPEC-0220 proposed: adapters externos"]
fn test_ac_0220_01_pgwire_loopback() {}

#[test] // @spec AC-0220-02
#[ignore = "SPEC-0220 proposed: adapters externos"]
fn test_ac_0220_02_kms_fail_closed() {}

#[test] // @spec AC-0220-03
#[ignore = "SPEC-0220 proposed: adapters externos"]
fn test_ac_0220_03_otlp_http() {}

#[test] // @spec AC-0220-04
#[ignore = "SPEC-0220 proposed: adapters externos"]
fn test_ac_0220_04_object_store_backup() {}

#[test] // @spec AC-0220-05
#[ignore = "SPEC-0220 proposed: adapters externos"]
fn test_ac_0220_05_onnx_optional() {}

#[test] // @spec AC-0221-01
#[ignore = "SPEC-0221 proposed: auditoria PQC"]
fn test_ac_0221_01_pqc_audit_report() {}

#[test] // @spec AC-0221-02
#[ignore = "SPEC-0221 proposed: auditoria PQC"]
fn test_ac_0221_02_pqc_remediation() {}

#[test] // @spec AC-0221-03
#[ignore = "SPEC-0221 proposed: auditoria PQC"]
fn test_ac_0221_03_pqc_off_by_default() {}
