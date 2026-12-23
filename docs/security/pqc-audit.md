# Auditoría PQC — paquete de evidencia (SPEC-0221)

Generado: 2026-12-02 (reproducible con `python scripts/pqc_audit.py`).

## Alcance

- ML-KEM-768 (FIPS 203) y híbrido X25519+ML-KEM.
- Serialización y keystore `pq_keys`.
- Feature `post-quantum`: OFF por defecto.

## Modelo de amenazas

| Amenaza | Mitigación | Evidencia |
|---|---|---|
| Harvest-now-decrypt-later | ML-KEM/híbrido | KAT ACVP + revisión externa |
| Downgrade a clásico | híbrido + flag explícito | inspección de configuración |
| Nonce reuse | nonce por operación | tests de keystore |
| Clave filtrada | zeroización | revisión de `zeroize` |
| Serialización ambigua | versión + longitud | tests de formato |
| Canal lateral | revisión externa | auditoría independiente |

## Checks ejecutables

```text
cargo test -p ruscadb-crypto --features post-quantum
python scripts/pqc_audit.py --check
```

- KAT/ACVP: `crates/ruscadb-crypto/tests/post_quantum.rs`.
- `post-quantum` en `default`: **no**.
- Keystore: tests de roundtrip/tamper en `crates/ruscadb-crypto`.

## Hallazgos

- Locales: **0 críticos/altos abiertos** en los checks automáticos.
- Externos: **auditoría independiente pendiente** (decisión operativa).

## Decisión

Mantener `post-quantum` off por defecto hasta el cierre externo y la
aprobación explícita de activación.
