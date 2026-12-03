---
id: SPEC-0221
feature: pqc_audit
status: implemented
maturity: real
owner: security-team
appetite_days: 10
boundaries:
  crates: [ruscadb-crypto]
  files:
    - crates/ruscadb-crypto/src/post_quantum.rs
    - docs/adr/ADR-0180-post-quantum.md
    - docs/security/pqc-audit.md
  out_of_scope:
    - implementar ML-KEM desde cero
    - cambiar defaults o activar PQC por defecto
    - certificación FIPS/Common Criteria
    - auditoría de la biblioteca upstream
fr:
  - { id: FR-0221-01, desc: "definir alcance, modelo de amenazas y evidencia reproducible de ML-KEM/híbrido" }
  - { id: FR-0221-02, desc: "auditoría externa independiente del camino PQ y gestión de claves" }
  - { id: FR-0221-03, desc: "informe con hallazgos clasificados y plan de remediación con dueño/plazo" }
  - { id: FR-0221-04, desc: "remediar hallazgos y re-ejecutar KAT/ACVP + tests de keystore" }
nf:
  - { id: NF-0221-01, desc: "feature post-quantum sigue off por defecto hasta cierre y aprobación" }
  - { id: NF-0221-02, desc: "sin regresiones en KAT ACVP ni en el keystore; 0 hallazgos críticos/altos abiertos" }
  - { id: NF-0221-03, desc: "evidencia reproducible: versiones, hashes, comandos y resultados" }
acceptance_criteria:
  - id: AC-0221-01
    given: el módulo crypto con feature post-quantum
    when: se ejecuta el harness de evidencia
    then: informe con alcance, amenazas, checks y estado reproducible
    test: test_ac_0221_01_pqc_audit_report
  - id: AC-0221-02
    given: hallazgos de la auditoría
    when: se corrigen
    then: KAT/ACVP y tests de keystore verdes; feature revisada y aprobada
    test: test_ac_0221_02_pqc_remediation
  - id: AC-0221-03
    given: la build por defecto sin la feature
    when: se inspeccionan símbolos/dependencias
    then: ML-KEM no está activo ni enlazado por defecto
    test: test_ac_0221_03_pqc_off_by_default
exit_criteria:
  - python scripts/pqc_audit.py --check
  - informe externo adjunto o enlazado (sign-off operativo pendiente)
  - cargo test -p ruscadb-crypto --all-features
  - cargo xtask trace / contract / audit verdes
  - checklist de remediación con 0 críticos/altos abiertos
rollback:
  - mantener feature off; el camino clásico X25519/ChaCha20 sigue siendo el default
sandbox:
  - cargo test -p ruscadb-crypto --features post-quantum
---
# SPEC-0221 — Auditoría PQC externa

## Contexto

ML-KEM-768/híbrido está implementado (SPEC-0180) con KAT ACVP, pero no hay
auditoría externa independiente y la feature sigue off por defecto. Un KAT
demuestra vectores conocidos, no ausencia de fallos de implementación, manejo
de nonces, zeroización o gestión de claves. Esta spec define el cierre de
auditoría; **no es implementable como código en este corte**.

Fuentes: NIST FIPS 203 (ML-KEM) y ACVP; ver
`docs/research/frontier-2026-12-02-heavy-gaps.md` (H7, seguridad).

## Superficie

- `post_quantum.rs`: ML-KEM, híbrido X25519+ML-KEM, serialización.
- Keystore `pq_keys` y su ciclo de vida.
- Informe en `docs/security/pqc-audit.md` (local-only si contiene detalles).

Fuera de alcance: implementar ML-KEM desde cero, cambiar defaults, FIPS/CC y
auditar la biblioteca upstream.

## Notas de diseño

### Alcance de auditoría

1. Corrección de ML-KEM (encaps/decaps, rechazo de ciphertext inválido).
2. Híbrido: combinación de secretos, domain separation, downgrade.
3. Keystore: generación, almacenamiento, rotación, borrado y zeroización.
4. Serialización: versionado, integridad, compatibilidad.
5. Lado canal: nonces, AEAD, manejo de errores y timing.

### Entregables

- Modelo de amenazas y activos.
- Hallazgos con severidad (crítico/alto/medio/bajo/informativo).
- Evidencia reproducible (comandos, hashes, versiones).
- Plan de remediación con dueño y plazo.
- Decisión de activación (mantener off hasta cierre).

### Remediación

- Parche + test de regresión por hallazgo.
- Re-ejecutar KAT/ACVP y tests de keystore.
- Revisión independiente del parche (maker-checker).

## Criterios de cierre

```text
auditoría: independiente, reproducible, con evidencia
remediación: 0 hallazgos críticos/altos abiertos
regresión: KAT/ACVP + keystore verdes
default: feature off hasta aprobación explícita
```

## Riesgos

- Dependencia de un auditor externo y plazos.
- Confundir KAT con auditoría de implementación.
- Activar PQC por defecto sin cierre ni migración de claves.
- Filtrar detalles sensibles en el informe público.

## Plan de pruebas

| Nivel | Prueba | Gate |
|---|---|---|
| Unitario | KAT/ACVP, híbrido, keystore, zeroización | `cargo test -p ruscadb-crypto` |
| Aceptación | AC-0221-01..03 | `cargo xtask trace` |
| Auditoría | revisión externa con evidencia reproducible | informe aprobado |
| Regresión | KAT + keystore tras cada parche | 0 fallos |
| Default | build sin feature no enlaza ML-KEM | inspección de símbolos |

## Observabilidad y compatibilidad

- La feature sigue off por defecto; el camino clásico no cambia.
- Serialización versionada y migración de claves documentada antes de activar.
- El informe público se redacta sin secretos, claves ni rutas internas.

## Estado y desbloqueo

- **Estado**: `proposed/stub`; la auditoría externa no ha comenzado.
- **Bloqueo**: contratación/agenda del auditor y modelo de amenazas firmado.
- **Para pasar a `accepted`**: informe con 0 críticos/altos abiertos y
  remediación verificada.
