# Auditoría de arquitectura de RuscaDB (2026-12-02)

> Auditoría **de solo lectura** del repo RuscaDB desde la sesión de Misellium.
> Política cross-proyecto: aquí no se edita código ni se commitea en RuscaDB;
> el entregable es este research + la spec propuesta en `specs/`.
> Método: lectura de `AGENTS.md`, `architecture.toml`, `unsafe-allowlist.toml`,
> `Cargo.toml`, `crates/xtask`, workflows y medición del árbol `crates/**/src`.

## 1. Foto medida

| Métrica | Valor | Cómo se midió |
|---|---|---|
| Crates del workspace | 23 | `Cargo.toml` (`members`) |
| Ficheros `.rs` en `crates/**/src` | 159 | recorrido del árbol |
| Ficheros > 1 000 líneas | 14 | conteo de líneas |
| Fichero mayor | `crates/ruscadb-ffi/src/lib.rs` **2 829** | conteo |
| Siguientes | `ruscadb/src/table_api.rs` 2 657; `ruscadb-query/src/parser.rs` 1 997; `ruscadb-wal/src/lib.rs` 1 825 | conteo |
| `unsafe` fuera de `ruscadb-ffi` | 0 | presupuesto `unsafe-allowlist.toml` |
| Presupuesto `unsafe` de `ruscadb-ffi` | 108 bloques | `unsafe-allowlist.toml` |
| Lints de workspace | `missing_docs = warn`, `unwrap_used = warn`, `expect_used = warn` | `Cargo.toml` (`[workspace.lints]`) |
| `.expect()` en región de producción | 27 (26 en `wal/src/crash_tests.rs`, 1 en `xtask/judge.rs`) | conteo sin `#[cfg(test)]` |
| Specs | 208 implementadas + plantilla | `specs/*.md` |
| CI | fmt+clippy `-D warnings`, test matriz, deny+audit, semver, SLO, nightly | `.github/workflows/` |

## 2. Lo que ya está bien (no tocar)

| Práctica | Evidencia |
|---|---|
| Hexagonal con contrato declarado | `architecture.toml` + `cargo xtask check-architecture` (aristas prohibidas y ciclos) |
| Presupuesto de `unsafe` por crate | `unsafe-allowlist.toml` + `cargo xtask check-unsafe`; 0 fuera de FFI |
| Errores tipados y extensibles | `RuscaError` con `#[non_exhaustive]` y `thiserror` (`SPEC-0078`) |
| Estabilidad de API en PR | `.github/workflows/semver.yml` con `cargo-semver-checks` contra baseline git |
| Suministro | `deny.toml` + `cargo-deny`/`cargo-audit` en `ci.yml` |
| Trazabilidad spec↔test | `cargo xtask trace` (cada AC `test_ac_*` debe existir) |
| Mutación y cobertura | score 70 % merge / 85 % nightly; `branch-coverage.json` |
| Rendimiento | `benches/` + `cargo xtask bench-gate` |
| Docs vivas | `scripts/check_docs.py`, `docs/README.md`, índice de specs generado |

## 3. Gaps (ordenados por impacto)

| # | Gap | Evidencia | Impacto |
|---|---|---|---|
| G1 | **No hay ratchet de tamaño de fichero/módulo** | `guards.rs` solo valida grafo y `unsafe`; el mayor fichero tiene 2 829 líneas y la mitad de los 14 mayores supera 1 000 | El coste de navegación y el riesgo de conflicto crecen sin freno; no hay señal en PR |
| G2 | **Lints de calidad en `warn`** | `missing_docs = "warn"`, `unwrap_used/expect_used = "warn"`; `cargo doc -D warnings` no falla por docs ausentes | `AGENTS.md` exige 0 `unwrap/expect` y docstrings ES, pero el CI no lo bloquea |
| G3 | **`unsafe` presupuestado por crate, no por fichero** | `ruscadb-ffi/src/lib.rs` 2 829 líneas con 108 bloques | Un fichero concentra toda la superficie C; revisar y dividir es más caro |
| G4 | **`#[non_exhaustive]` diferido** (conocido) | `specs/api_stability.md` lo excluye para `ScalarValue`/IR | Consumidores externos pueden romper al añadir variantes; ya está decidido y aplazado, no es un olvido |
| G5 | **FFI sin split por dominio** | un único `lib.rs` con vector/query/wal/multimodal | Dificulta presupuestos de `unsafe` por área y revisiones pequeñas |

## 4. Mejores prácticas aplicables (fuentes)

| Fuente | Aporte |
|---|---|
| Rust API Guidelines checklist (<https://rust-lang.github.io/api-guidelines/checklist.html>) | C-GOOD-ERR, C-STRUCT-PRIVATE, C-DEBUG, C-FAILURE: errores bien comportados y docs con errores/pánicos |
| `cargo-semver-checks` (<https://github.com/obi1kenobi/cargo-semver-checks>) | ya integrado; el gap es de cobertura de enums públicos (G4) |
| Metodología Go de este repo (`docs/research/frontier-2026-11-30-go-methodology.md`) | simplicidad/ortogonalidad, tooling de serie, ratchets y "lo que no se mide no se mantiene" |
| Estrategia de ratchets de Misellium (`tests/architecture_fitness.rs`, `xtask clean/simplicity`) | patrón probado: presupuesto por fichero, baseline versionado, **solo baja** |

## 5. Recomendaciones priorizadas

| Prioridad | Acción | Coste | Señal de éxito |
|---|---|---|---|
| **P0** | Ratchet de tamaño (spec `SPEC-0214`): baseline versionado + `cargo xtask check-size` en T1 | 1-2 días | PR que haga crecer un fichero > baseline falla |
| **P1** | Endurecer lints: `missing_docs = "deny"` en crates públicas; `unwrap_used/expect_used = "deny"` con `#[allow]` + razón en el crash harness | 0.5-1 día | `cargo clippy -D warnings` falla ante un `expect` nuevo |
| **P2** | Split de `ruscadb-ffi` por dominio con presupuesto `unsafe` por fichero | 2-3 días | cada fichero FFI ≤ 600 líneas y presupuesto propio |
| **P3** | Reevaluar `non_exhaustive` de `ScalarValue`/IR con un plan de migración (ripple medido) | 3-5 días | `cargo-semver-checks` cubre enums públicos |
| **P4** | Split de `table_api.rs` y `parser.rs` guiado por el ratchet P0 | 2-4 días | ≤ 800 líneas por módulo |

## 6. Lo no aplicado (y por qué)

- **No se modificó código de RuscaDB**: la sesión es de Misellium; la política
  cross-proyecto prohíbe editar/commitear en otro repo. El entregable es la
  spec `SPEC-0214` para que su dueño la implemente con su gate T1.
- **No se ejecutó el gate T1 de RuscaDB**: compilar el workspace desde otra
  sesión viola su aislamiento de `CARGO_TARGET_DIR`; la evidencia es estática.
- **No se propone `non_exhaustive` inmediato** (G4): ya está evaluado y
  diferido en su propia spec; repetirlo sería ruido.
