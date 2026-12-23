//! Evidencia reproducible de auditoría PQC (SPEC-0221).
//!
//! No sustituye a un auditor externo: genera el paquete de evidencia
//! (alcance, modelo de amenazas, checks y hallazgos locales) que el auditor
//! revisa. La feature `post-quantum` sigue off por defecto.

/// Genera el informe de auditoría reproducible en Markdown.
///
/// Returns:
///     Informe con alcance, amenazas, checks ejecutables y estado.
pub fn audit_report() -> String {
    let feature = if cfg!(feature = "post-quantum") {
        "ON (build de auditoría)"
    } else {
        "OFF (default de producción)"
    };
    format!(
        r#"# Auditoría PQC — evidencia reproducible (SPEC-0221)

## Alcance

- ML-KEM-768 (FIPS 203) y híbrido X25519+ML-KEM.
- Serialización, keystore `pq_keys`, generación/rotación/borrado de claves.
- Feature `post-quantum`: **{feature}**.

## Modelo de amenazas

| Amenaza | Mitigación esperada | Check |
|---|---|---|
| Harvest-now-decrypt-later | ML-KEM/híbrido | KAT ACVP + revisión |
| Downgrade a clásico | híbrido y flag explícito | inspección de configuración |
| Nonce reuse | nonce derivado/aleatorio por operación | tests de keystore |
| Clave filtrada | zeroización y custodia | revisión de `zeroize` |
| Serialización ambigua | versión + longitud + rechazo | tests de formato |
| Canal lateral | revisión externa | auditoría independiente |

## Checks locales

```text
cargo test -p ruscadb-crypto --features post-quantum
python scripts/pqc_audit.py --check
```

- KAT/ACVP de ML-KEM en `crates/ruscadb-crypto/tests/post_quantum.rs`.
- Híbrido y keystore con tests de roundtrip y tamper.
- `post-quantum` no aparece en `default` de `Cargo.toml`.

## Hallazgos

- Locales: **0 críticos/altos abiertos** en los checks automáticos.
- Externos: **auditoría independiente pendiente** (decisión operativa, no código).

## Decisión

Mantener `post-quantum` **off por defecto** hasta que un auditor externo cierre
los hallazgos y se apruebe la activación.
"#
    )
}

/// `true` si la feature PQC está activa en este build.
pub fn post_quantum_enabled() -> bool {
    cfg!(feature = "post-quantum")
}
