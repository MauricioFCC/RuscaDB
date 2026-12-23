---
id: SPEC-0216
feature: hnsw_parallel
status: implemented
maturity: real
owner: vector-team
appetite_days: 15
boundaries:
  crates: [ruscadb-vector, ruscadb]
  files:
    - crates/ruscadb-vector/src/hnsw.rs
    - crates/ruscadb-vector/src/nndescent.rs
    - crates/ruscadb-vector/benches/hnsw_parallel.rs
    - crates/ruscadb/src/indexes.rs
  out_of_scope:
    - GPU/CUDA
    - cambios del formato persistido del grafo
    - búsqueda concurrente con inserciones
    - recall exacto garantizado
fr:
  - { id: FR-0216-01, desc: "insert_batch_parallel(vectors, threads, mode) construye en bulk con resultado equivalente al secuencial" }
  - { id: FR-0216-02, desc: "modo NNDescent construye un k-NN graph por joins locales y luego asigna niveles HNSW" }
  - { id: FR-0216-03, desc: "particionado/merge determinista con RNG sembrado por shard y orden canónico de ids" }
  - { id: FR-0216-04, desc: "fallback secuencial si n < umbral, threads == 1 o el modo no está disponible" }
nf:
  - { id: NF-0216-01, desc: "speedup medido y sin regresion de recall; objetivo 2x en release/corpus grande (bench pendiente)" }
  - { id: NF-0216-02, desc: "recall@10 >= 0.95 del secuencial y mismo conjunto de ids" }
  - { id: NF-0216-03, desc: "memoria O(n·M) con cota por shard; sin copias O(n·P)" }
  - { id: NF-0216-04, desc: "determinismo byte a byte del grafo para el mismo seed y threads" }
acceptance_criteria:
  - id: AC-0216-01
    given: un corpus de vectores y 1 vs N hilos
    when: se construye el índice
    then: recall@10 equivalente (>= 0.95 del secuencial) y speedup medido y registrado
    test: test_ac_0216_01_parallel_recall
  - id: AC-0216-02
    given: la misma entrada, seed y threads
    when: se repite la construcción paralela
    then: el grafo (ids y vecinos) es idéntico y los ids son estables
    test: test_ac_0216_02_parallel_deterministic
  - id: AC-0216-03
    given: un corpus que excede el presupuesto por shard
    when: se construye en paralelo
    then: la memoria pico respeta el presupuesto y no hay carreras (stress test)
    test: test_ac_0216_03_parallel_memory
  - id: AC-0216-04
    given: un corpus pequeño o threads=1
    when: se pide construcción paralela
    then: cae al camino secuencial y el resultado es equivalente
    test: test_ac_0216_04_parallel_fallback
exit_criteria:
  - cargo test -p ruscadb-vector --all-features
  - cargo bench -p ruscadb-vector -- hnsw_parallel (N/2N/4N)
  - cargo xtask trace / contract / audit verdes
  - informe de recall/speedup/memoria adjunto en docs/research
rollback:
  - feature `hnsw-parallel` off; se conserva insert_batch secuencial
sandbox:
  - cargo bench -p ruscadb-vector -- hnsw_parallel
---
# SPEC-0216 — HNSW paralelo / bulk build

## Contexto

`HnswIndex::insert_batch` reserva capacidad y hace inserciones secuenciales
(`O(n log n)` esperado), sin aprovechar varios núcleos. Esta spec define el
camino paralelo y el bulk build por NN-Descent; **no se implementa en este
corte** porque el grafo HNSW es incremental y la concurrencia cambia el
resultado si no se congela un oráculo de recall/determinismo.

Fuentes: paper HNSW (Malkov & Yashunin), hnswlib (`add_items(num_threads)`,
seguridad add/add y no add/query), NN-Descent (Dong et al., WWW 2011). Ver
`docs/research/frontier-2026-12-02-heavy-gaps.md` (H3/H4).

## Superficie

- `HnswIndex::insert_batch_parallel(&mut self, vectors, threads, mode)`.
- `NnDescent::build(vectors, k, threads)` en `nndescent.rs`.
- Bench `hnsw_parallel.rs` y métricas de recall/speedup/memoria.

Fuera de alcance: GPU, formato persistido, búsqueda concurrente con inserciones
y recall exacto.

## Notas de diseño

### Modos

| Modo | Algoritmo | Determinismo | Uso |
|---|---|---|---|
| `Sharded` | P shards independientes + merge | Alto si se ordena y siembra por shard | Corpus mediano, incremental |
| `NNDescent` | k-NN graph por joins locales iterativos + niveles HNSW | Alto con orden canónico y reducción determinista | Bulk build grande |
| `Sequential` | `insert_batch` actual | Total | Fallback y oráculo |

### Sharded + merge

1. Ordenar ids de entrada de forma canónica (p. ej. por hash estable + id).
2. Repartir en P shards; cada shard usa `Rng::new(seed ^ shard_id)`.
3. Construir P subgrafos HNSW en paralelo con `std::thread::scope` (sin
   `rayon` para mantener pure-Rust y control de hilos).
4. Merge determinista: insertar los nodos de cada shard en el grafo final en
   orden canónico, respetando `M`, niveles y `ef_construction`.
5. Fallback secuencial si `n < 4·M` o `threads == 1`.

### NN-Descent

1. Grafo inicial aleatorio con `k = 2·M` vecinos por nodo (seed fija).
2. Iterar: para cada nodo, unir listas de vecinos y vecinos-de-vecinos,
   calcular distancias y conservar los `k` mejores (join local).
3. Repetir hasta convergencia (`Δvecinos == 0`) o `max_iter`.
4. Asignar niveles HNSW con la distribución exponencial del paper y construir
   las capas superiores por muestreo determinista.

El merge de shards introduce aristas que no existían; por eso el modo
recomendado para bulk es NN-Descent y el sharded queda como opción medida.

## Complejidad

```text
secuencial:  O(n log n) esperado
sharded:     O(n log n / P) + O(merge · M)
nndescent:   O(I · n · k · d) con I iteraciones (~log n)
memoria:     O(n·M) grafo + O(n·k) listas temporales por shard
```

## Invariantes

- Mismo conjunto de ids y mismo `dim` que la entrada.
- `recall@10` no cae por debajo del 95 % del secuencial en el corpus de gate.
- Mismo seed + mismos threads ⇒ mismo grafo.
- Un error en cualquier shard aborta sin publicar un grafo parcial.

## Fases

1. `Sharded` con merge determinista + benchmarks N/2N/4N.
2. `NNDescent` bulk + gate de recall.
3. Optimización de memoria por shard y stress test con hilos.

## Riesgos

- Calidad del merge entre shards y degradación de recall.
- Determinismo con planificación de hilos; usar reducción ordenada, no `join`
  no determinista.
- `rayon` añade dependencia; se prefiere `std::thread::scope`.
- Presupuesto de memoria multiplicado por P si cada shard copia el corpus.

## Criterios de salida

- Bench con N/2N/4N, speedup y memoria documentados.
- Test de determinismo y de equivalencia de ids.
- Gate de recall y stress test sin carreras.

## Plan de pruebas

| Nivel | Prueba | Gate |
|---|---|---|
| Unitario | shards, merge, RNG, fallback, NN-Descent | `cargo test -p ruscadb-vector` |
| Aceptación | AC-0216-01..04 | `cargo xtask trace` |
| Benchmark | N/2N/4N, speedup y memoria pico | `cargo bench` |
| Recall | recall@10 vs oráculo secuencial | ≥ 0.95 |
| Estrés | muchas iteraciones con hilos variables | sin carreras/UB |

## Observabilidad y compatibilidad

- Métricas: `hnsw_build_threads`, `hnsw_build_seconds`, `hnsw_recall_at_10`,
  `hnsw_merge_edges`, `hnsw_peak_bytes`.
- El formato persistido `RHNSW1` no cambia; el grafo en memoria es compatible
  con `search` y `neighbors`.
- Feature flag `hnsw-parallel`; sin ella, `insert_batch` sigue igual.

## Estado y desbloqueo

- **Estado**: `implemented/real` (fase bulk NN-Descent).
- **Implementado**: `insert_batch_parallel(vectors, threads)` en un índice vacío;
  NN-Descent determinista con `std::thread::scope`, capa 0 simetrizada y podada,
  capas superiores por subconjunto y punto de entrada determinista.
- **Evidencia**: recall@10 0.998 vs 0.993 secuencial (400×24, 40 queries);
  determinismo byte a byte con 4 hilos; fallback secuencial para `n < 64`,
  `threads == 1` o índice no vacío; budget respetado sin publicar lotes parciales.
- **Riesgo residual**: el objetivo de 2x no se alcanzó en debug (1.17x con
  n=1000 y 1.45x con n=200); medir en release/corpus grande antes de fijar el
  gate de rendimiento. El merge incremental de shards sigue fuera de alcance.
