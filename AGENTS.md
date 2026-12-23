# AGENTS.md — RuscaDB

Base de datos **embebida, multi-modelo y multimodal** en Rust (SQLite para IA,
grafos y multimedia). Sin servidor, sin red. Fuente de verdad de diseño:
`docs/RuscaDB-roadmap.md`. Metodología: **SDD/SDAD + TDD adversarial + mutation
testing** (`specs/<feature>.md` antes del código).

## Mapa del repositorio

- `crates/ruscadb-core/` — dominio: `Record`, `ScalarValue`, `RuscaError`, `RecordId`.
- `crates/ruscadb-storage/` — buffer pool LRU-K + `PagedFile`.
- `crates/ruscadb-wal/` — WAL global (frames CRC32C, recovery, group commit, cifrado SPEC-0013).
- `crates/ruscadb-query/` — RQL: lexer + parser + IR (`SELECT`/`WHERE`/`KNN`/`TRAVERSE`/`EXPLAIN`/`MATCH`).
- `crates/ruscadb-vector/` — HNSW. `crates/ruscadb-graph/` — CSR.
- `crates/ruscadb-fvs/` — filtro híbrido pre/in/post + iFVS. `crates/ruscadb-btree/` — B+tree ordenado.
- `crates/ruscadb-multimodal/` — blob store CAS. `crates/ruscadb-fts/` — índice invertido + BM25.
- `crates/ruscadb-ai/` — embeddings locales (+ `static-embeddings`, SPEC-0083).
- `crates/ruscadb-ts/` — time-series (bucketing, ventanas, remuestreo).
- `crates/ruscadb-crypto/` — XChaCha20-Poly1305 + Argon2id + keystore KMS-lite (SPEC-0088).
- `crates/ruscadb-txn/` — MVCC snapshot isolation + manifiesto.
- `crates/ruscadb-mcp/` — servidor MCP por stdio (tools/resources + `session/auth`).
- `crates/ruscadb/` — **fachada / composition root** (cablea todo, `Database`) + `examples/` ejecutables (SPEC-0087).
- `crates/ruscadb-ffi|py|node|wasm/` — bindings (C-ABI + wrappers). `crates/ruscadb-testkit/` — utilidades de test.
- `crates/xtask/` — `cargo xtask trace` / `contract` / `how` (mapa de arquitectura).
- `specs/` — specs SDD. `scripts/` — guards y utilidades.

## Reglas de arquitectura (hexagonal)

- Las flechas de dependencia apuntan **siempre hacia `ruscadb-core`**.
- Un adapter **no** depende de otro adapter; la composición vive en la fachada.
- Guard obligatorio: `cargo xtask check-architecture` (0 ciclos, 0 aristas prohibidas).
- Ratchet de tamaño: `cargo xtask check-size` (los `.rs` sobre 800 líneas se
  congelan en `size-baseline.txt`; `--update` solo baja).
- `unsafe` solo en `ruscadb-ffi` (presupuesto en `unsafe-allowlist.toml`); todo
  bloque con `// SAFETY:`. `cargo xtask check-unsafe`.
- Ratchet de complejidad por función (FF-06): `cargo xtask check-complexity`
  (`complexity-baseline.txt`, `[complexity]` en `architecture.toml`; solo baja).
- Higiene de producción: `cargo xtask check-hygiene` (sin `unwrap`/`expect`/
  `panic!`/`todo!`/`unimplemented!`/`dbg!` fuera de `#[cfg(test)]`).
- Manifiesto de features: `cargo xtask check-features` (`FEATURES` ↔ `[features]`).
- Duplicación por bloques: `cargo xtask check-duplication`
  (`duplication-baseline.txt`, ventana de 12 líneas; solo baja).
- Compatibilidad de API pública: `cargo xtask api-manifest --check api-baseline.json`.

## Gate T1 (antes de commit)

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo doc --workspace --no-deps --all-features   # RUSTDOCFLAGS=-D warnings
cargo xtask check-architecture
cargo xtask check-size
cargo xtask check-unsafe
cargo xtask check-complexity
cargo xtask check-hygiene
cargo xtask check-duplication
cargo xtask check-features
cargo xtask api-manifest --check api-baseline.json
python scripts/check_ci_config.py
python scripts/check_disk.py --min-free-gb 10
python scripts/check_docs.py
cargo xtask check-specs
cargo xtask trace
cargo xtask contract
cargo xtask audit
```

Compilación diferida (orden del gate): durante la escritura **no** se
compila por archivo ni por paso; escribe el código y los tests completos de
la unidad de trabajo y ejecuta este gate **una sola vez** al cerrarla. Fase
de corrección: un error a la vez con `cargo check`, nunca corregir en lote
y recompilar una vez.

Cada AC de una spec debe tener un test `test_ac_XXXX_NN_*` (lo exige
`cargo xtask trace`). Mutation score ≥ 70% para merge, ≥ 85% nightly.

## Aislamiento anti-contaminación (OBLIGATORIO)

Ver `.opencode/config/rust-isolation.md`. Resumen:

- **Nunca** compartas `CARGO_TARGET_DIR` entre agentes (el plugin
  `.opencode/plugin/cargo-isolation.js` lo aísla por sesión; manual:
  `pwsh scripts/isolated-cargo.ps1 <args>`).
- Mutación **sin** `--in-place`; si lo usas, `cargo clean -p <crate>` antes y después.
- `cargo clean -p <crate>` antes de verificar si sospechas contaminación.
- En trabajo paralelo: `cargo fmt -p <crate>` (nunca `--all`) y **un crate por agente**.

## Convenciones

- Código en inglés; docstrings/README/commits en español.
- Conventional Commits: `type(scope): descripción`.
- Docstrings ES con `Args/Returns/Raises`; sin `unwrap/expect` en producción.
- `#![forbid(unsafe_code)]` salvo `ruscadb-ffi`.
- `README.md` es **mantenido a mano** (público, inglés): **no** lo regeneres con
  `SWARMIND/scripts/deploy_all.py`; en este proyecto ejecútalo con `--sync-only`.
- Información **local-only** (no se pushea): ADRs en `docs/adr/` y el mirror
  `.opencode/` (salvo `.opencode/config/` y `.opencode/plugin/`). Al copiar el
  proyecto a otro disco, inclúyelos aparte si quieres preservarlos.

## Metodología Go aplicada a RuscaDB (2026-11-30)

> Investigación: `docs/research/frontier-2026-11-30-go-methodology.md`.
> Go se creó (2007) por dolores de ingeniería —builds lentos, dependencias
> incontroladas, dialectos, poca comprensión—, no por añadir features. Se adopta
> su **método**, no su runtime.

### Principios operativos

| # | Principio Go | Regla en RuscaDB |
|---|---|---|
| G1 | Simplicidad primero | KISS; una feature solo entra si su complejidad se paga. Preferir menos conceptos y APIs pequeñas. |
| G2 | Ortogonalidad | Cada capa/adaptador hace una cosa; traits/ports pequeños; sin dependencias laterales entre adapters. |
| G3 | Composición > herencia | Composición de crates/módulos y traits; sin jerarquías profundas ni estado global mutable. |
| G4 | Spec antes que código | `specs/<feature>.md` + ACs testeables antes de implementar (ya obligatorio). |
| G5 | Errores como valores | `Result<T, RuscaError>` con WHAT+WHY+WHERE; nunca `unwrap/expect` en producción ni errores silenciosos. |
| G6 | Tooling de serie | `cargo fmt` (gofmt), `clippy` (vet), `test`, `doc`, `xtask` (trace/contract/audit) y gates T1. El tooling no es opcional. |
| G7 | Compatibilidad aditiva | ABI/semver: símbolos y campos nuevos; no romper firmas existentes. Deprecación explícita y documentada. |
| G8 | "Do less, enable more" | Resolver bien el núcleo embebido; los adapters externos (pgwire, KMS, S3, Arrow IPC) se inyectan, no se fuerzan. |
| G9 | Un dueño de escritura | Single-writer + group commit + locks acotados; no compartir estado mutable entre hilos. La concurrencia se diseña, no se improvisa. |
| G10 | Documentación ejecutable | Docstrings ES con Args/Returns/Errors, ejemplos en `docs/` y `check_docs.py`; el README se mantiene a mano. |

### Protocolo de reducción de complejidad (`O(n²)→O(n)` / `O(n log n)`)

Antes de afirmar una mejora:

1. **Medir** N/2N/4N con el mismo hardware/dataset; registrar `t(N)`, ratios y
   memoria. Sin medición no hay claim (VER).
2. **Congelar el oráculo**: guardar salida/AC del camino anterior; el nuevo debe
   ser equivalente (filas, orden cuando aplique, efectos y durabilidad).
3. **Buscar trabajo repetido**: I/O o fsync por fila, rebuild de índice por fila,
   parseo por bind, `Vec::contains` en bucles, serialización de catálogo por
   operación, materialización innecesaria.
4. **Sustituir por lote/streaming**: `insert_many`, un `finalize()` por lote,
   `HnswIndex::insert_batch`, AST de prepared, Arrow `RecordBatch`, JSONL con
   chunks, `execute_stream` con memoria O(1).
5. **Documentar la fórmula** antes→después y el invariante de memoria en la spec
   y en el research trail.
6. **Gate de linealidad**: `t(2N)/t(N) ≤ 2.5` (o umbral justificado) + test de
   equivalencia contra el oráculo. Un benchmark sin test no es gate.
7. **Instrumentar contadores** (`index_build_count`, builds de índice, parseos)
   para que los tests detecten regresiones, no solo el benchmark.
8. **Ratchet**: si una ruta nueva es más rápida y equivalente, fijar el umbral en
   CI/nightly y no volver al camino cuadrático.

### Checklist Go-style antes de merge

```text
[ ] spec + ACs testeables; sin feature "porque sí"
[ ] API mínima y ortogonal; sin duplicar conceptos
[ ] errores tipados WHAT+WHY+WHERE; 0 unwrap/expect en producción
[ ] fmt + clippy + test + doc + xtask gates verdes
[ ] benchmark N/2N/4N y oráculo congelado si cambia complejidad
[ ] contador/instrumentación para la regresión
[ ] compatibilidad aditiva del ABI y docs actualizadas
[ ] lo no aplicado declarado con motivo
```

### Antipatrones prohibidos

- Añadir una feature compleja sin medir su coste/beneficio.
- Aceptar `O(n²)` accidental en un bucle de escritura/lectura.
- Cambiar una firma pública o el formato persistido sin spec de migración.
- Confiar en "parece más rápido" sin N/2N/4N ni test de equivalencia.
- Introducir runtime/GC/estado global por moda: Rust ya da memoria y concurrencia
  seguras; se usa lo que el dominio necesita.
