# Matriz de features y fallbacks de fachada (2026-12-23)

> **Fecha**: 2026-12-23. **Alcance**: compilacion de `ruscadb` sin features
> default y con cada feature individual; fallbacks exactos para APIs cuya
> implementacion vive en features opcionales.

## 1. Problema

`crates/ruscadb/Cargo.toml` declara 77 features publicas, pero `ruscadb` no
compilaba con `--no-default-features`: modulos incondicionales referenciaban
modulos gateados y `lib.rs` re-exportaba `prepared_real` sin `cfg`. Ademas, el
manifiesto `FEATURES` de `features.rs` omitia 6 features y varias features
compuestas no declaraban su feature base (`geo` usaba `rtree-split`, `sync`
usaba `crdt-sync`, `branching` usaba `cow-btree`, `ivf-clustering` usaba
`ivf-pq`, `otel-real` usaba `otel`, `prepared` usaba `prepared-real`).

## 2. Evidencia externa

- Cargo Book, *Features*: las features son aditivas y deben declarar las
  features que habilitan (`ico = ["bmp", "png"]`); la matriz debe probarse con
  `--no-default-features` y combinaciones (https://doc.rust-lang.org/cargo/reference/features.html,
  consultado 2026-12-23).
- Rust Reference, *Conditional compilation*: `#[cfg(feature = "...")]`,
  `all`/`any`/`not` y `cfg_attr` (https://doc.rust-lang.org/reference/conditional-compilation.html,
  consultado 2026-12-23).
- `ruscadb` ya usa `ruscadb-txn`, `crc32c` y `rustcrc` sin feature opcional;
  `crc32c::crc32c_append(crc, data)` replica el streaming de `PageChecksum`
  (`SPEC-0167`) sin duplicar la tabla.

## 3. Hipotesis evaluadas

| # | Hipotesis | Veredicto |
|---|---|---|
| H1 | Gatear todos los metodos que dependen de una feature opcional con `#[cfg]` y dejar que el consumidor decida. | Rechazada: `executor/knn.rs` y `crates/ruscadb-ffi` llaman `search_vectors_quantized/filtered` incondicionalmente; gatear rompe la API de modos `QUANTIZED`/`FILTERED`. |
| H2 | Fallback exacto para KNN cuantizado/filtrado, GC y fingerprint cuando la feature no esta activa; gatear solo lo que cambia el tipo de retorno o el contrato de la API (`save/load_vector_snapshot`, `PreparedStatement`). | **Adoptada**: preserva compilacion y contrato sin `cfg` en consumidores; el coste sin feature es el camino exacto. |
| H3 | Declarar las implicaciones en `Cargo.toml` y hacer que `FEATURES` se genere desde el manifiesto en build-time. | Rechazada para este ciclo: introduce `build.rs` y un archivo generado. El test de `tests/feature_matrix.rs` valida el manifiesto en tiempo de test con coste cero. |

## 4. Diseno y complejidad

- **Manifiesto**: `FEATURES` (slice estatico, `O(1)` const) se compara contra las
  claves de `[features]` de `Cargo.toml` en el test; sin coste en runtime.
- **KNN sin `rabitq`**: `quantized_vector_search` pasa de `O(n log n)` con
  codificacion 1 bit/dim + rerank a `quantized_exact` (`O(n * d)`), mismo
  resultado ordenado y mismas distancias exactas; el contrato es equivalente.
- **KNN filtrado sin `acorn`**: `acorn_search` delega en
  `filtered_vector_search` (FVS pre/in/post por selectividad); mismo filtrado
  `allowed` y orden por distancia.
- **GC sin `mvcc-gc-real`**: `collect_obsolete` evalua
  `deleted_tx.is_some_and(|deleted| deleted < watermark)`, idéntico al
  horizonte del recolector real cuando no hay snapshots activos (que es el
  caso de `Database::reap`).
- **Fingerprint sin `page-checksums`**: `crc32c::crc32c_append(crc, page.data())`
  en lugar de `PageChecksum::update`, mismo CRC-32C Castagnoli bit a bit.
- **Gateo de API**: `save_vector_snapshot`/`load_vector_snapshot` requieren
  `persistent-hnsw` (el tipo `PersistentHnsw` no existe sin ella);
  `PreparedStatement` requiere `prepared` + `prepared-real`; `PreparedHandle` y
  los tipos de `prepared_real` requieren `prepared-real`.

## 5. Verificacion

- `cargo check -p ruscadb --no-default-features`: OK.
- Matriz de 77 features individuales con
  `cargo check -p ruscadb --no-default-features --features <f>`: 77/77 OK.
- `cargo test -p ruscadb --test feature_matrix` y
  `cargo test -p ruscadb --test spec_0187_operability`: OK.
- Gates `cargo xtask check-specs`, `trace`, `contract`, `audit`,
  `check-architecture`, `check-size`, `check-unsafe`, `check-changelog` y
  `scripts/check_docs.py`: OK.

## 6. Lo no aplicado

- Compilar **todos** los targets de test de integracion con
  `--no-default-features`: varios archivos usan APIs que dependen de features
  default (`Database::execute` con modos, `materialized_views`, etc.). La
  matriz cubre la libreria (que es la superficie publica de la feature) y los
  tests de `feature_matrix.rs`/`spec_0187_operability.rs`; ampliar la matriz a
  cada archivo de test es una tarea de mantenimiento separada.
- Features con dependencias externas (`arrow-flight`, `pgwire-tls`,
  `otel-http`): se valida que compilan con `--features` individual, pero su
  suite de red/TLS no entra en T1 por coste de compilacion de `tokio`/`tonic`.
