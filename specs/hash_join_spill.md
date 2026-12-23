---
id: SPEC-0218
feature: hash_join_spill
status: implemented
maturity: real
owner: query-team
appetite_days: 15
boundaries:
  crates: [ruscadb, ruscadb-storage]
  files:
    - crates/ruscadb/src/join.rs
    - crates/ruscadb/src/database.rs
    - crates/ruscadb/src/executor/execute.rs
    - crates/ruscadb/tests/join_spill.rs
  out_of_scope:
    - sort-merge join
    - particionado distribuido
    - compresión de spill
    - joins de más de dos entradas
fr:
  - { id: FR-0218-01, desc: "el hash join estima build_bytes y respeta max_memory_bytes antes de construir" }
  - { id: FR-0218-02, desc: "si excede, deriva a Grace/hybrid hash join con P particiones en temp_dir" }
  - { id: FR-0218-03, desc: "merge estable por partición con semántica LEFT/RIGHT idéntica al camino en memoria" }
  - { id: FR-0218-04, desc: "particionado recursivo si una partición sigue excediendo el presupuesto (skew)" }
nf:
  - { id: NF-0218-01, desc: "memoria O(presupuesto), no O(filas); I/O temporal acotada por temp_file_limit" }
  - { id: NF-0218-02, desc: "limpieza de temporales incluso ante error/panic (RAII) y base operativa tras abortar" }
  - { id: NF-0218-03, desc: "resultado canónico idéntico al camino en memoria (mismas filas, mismo orden cuando aplique)" }
acceptance_criteria:
  - id: AC-0218-01
    given: un join cuyo build side excede el presupuesto
    when: se ejecuta con spill
    then: devuelve exactamente las mismas filas que el camino en memoria
    test: test_ac_0218_01_spill_equivalence
  - id: AC-0218-02
    given: un error durante la escritura/lectura del spill
    when: se aborta la query
    then: no quedan temporales y la base sigue operativa para otra query
    test: test_ac_0218_02_spill_cleanup
  - id: AC-0218-03
    given: LEFT/RIGHT join con claves sin match
    when: se fuerza spill
    then: se conservan las filas externas con NULL en el lado faltante
    test: test_ac_0218_03_spill_outer_join
  - id: AC-0218-04
    given: una partición sesgada que excede el presupuesto
    when: se procesa
    then: se procesa con nested-loop en streaming O(1) sin agotar memoria
    test: test_ac_0218_04_spill_skew
exit_criteria:
  - cargo test -p ruscadb --test join_spill
  - cargo test -p ruscadb-storage --all-features
  - cargo xtask trace / contract / audit verdes
  - bench de join mayor que memoria con presupuesto fijo
rollback:
  - feature `join-spill` off; vuelve el hash join en memoria sin cambios de formato
sandbox:
  - cargo test -p ruscadb --test join_spill -- --nocapture
---
# SPEC-0218 — Spill de hash join

## Contexto

El hash join construye `HashMap<JoinKey, Vec<&Record>>` en memoria. Un join
grande puede agotar RAM y abortar. PostgreSQL resuelve esto con `work_mem` y
`hash_mem_multiplier` (spill a temporales), y DuckDB con `temp_directory` y
soporte de operadores bloqueantes mayores que memoria. Esta spec define el
Grace/hybrid hash join de RuscaDB; **no se implementa en este corte** por el
alcance de I/O temporal, merge estable y recuperación.

Fuentes: PostgreSQL Resource Consumption (`work_mem`, `temp_file_limit`) y
DuckDB Tuning (spill, operadores bloqueantes). Ver
`docs/research/frontier-2026-12-02-heavy-gaps.md` (H6).

## Superficie

- `join.rs`: estimación de build side, particionado y merge.
- `database.rs`: `temp_dir`/`max_memory_bytes` ya existen; se añade
  `temp_file_limit` si falta.
- `tests/join_spill.rs`: equivalencia, limpieza, outer join y skew.

Fuera de alcance: sort-merge, distribuido, compresión y joins de más de dos
entradas.

## Notas de diseño

### Algoritmo

1. Estimar `build_bytes = filas · ancho_medio + overhead` (cota de admisión).
2. Si `build_bytes <= presupuesto`, camino actual en memoria.
3. Si excede: `P = ceil(build_bytes / presupuesto)` con `P >= 2`.
4. Escribir cada fila de build/probe a `temp_dir/join-<query>-<p>.bin` con
   `postcard` + longitud; usar `tempfile`/RAII para limpieza.
5. Procesar cada partición en memoria (hash build + probe) y emitir filas.
6. LEFT/RIGHT: conservar flags de no-match por partición de outer.
7. Si una partición sigue excediendo, reparticionar recursivamente con otra
   función hash (skew) hasta un límite; si no converge, fallar cerrado.

### Formato temporal

```text
[magic:u32][version:u8][key_len:u32][key][payload_len:u32][postcard(record)]...
```

- Orden estable dentro de cada partición (orden de lectura del build/probe).
- Checksum por bloque opcional; un archivo corrupto falla con error tipado.
- Nombres únicos por query para no colisionar entre sesiones.

### Limpieza

- `SpillDir` con `Drop` que elimina archivos y directorio.
- En error/panic, el drop corre; además se limpian restos con prefijo de query
  al abrir una nueva operación (idempotente).
- `temp_file_limit` se comprueba antes de cada escritura.

## Complejidad

```text
memoria: O(presupuesto) + buffers
tiempo:  O(N + M) + I/O de 2 escrituras/lecturas por partición
skew:    O(N log_P N) en el peor caso con reparticionado recursivo
```

## Invariantes

- Mismas filas y misma semántica que el camino en memoria.
- Ningún temporal sobrevive a la query (éxito o error).
- La memoria pico no supera el presupuesto configurado (salvo overhead medido).
- Un fallo de I/O no deja el motor en estado inconsistente.

## Fases

1. Estimación + Grace join de 2 particiones + equivalencia.
2. Outer joins + skew recursivo + límites de disco.
3. Métricas (`spill_bytes`, `partitions`, `peak_memory`) y bench.

## Riesgos

- Particiones sesgadas; sin recursión se degrada a OOM.
- Duplicación/pérdida de filas si el merge no es estable.
- Coste de fsync/limpieza; usar `tempfile` con drop seguro y no fsync por fila.
- Interacción con transacciones: el spill es efímero y no participa del WAL.

## Criterios de salida

- Test de equivalencia contra el oráculo en memoria (mismo conjunto y orden).
- Test de limpieza tras error y de outer join.
- Bench de un join mayor que memoria con presupuesto fijo.

## Plan de pruebas

| Nivel | Prueba | Gate |
|---|---|---|
| Unitario | particionado, hash, serialización, RAII | `cargo test -p ruscadb` |
| Aceptación | AC-0218-01..04 | `cargo xtask trace` |
| Equivalencia | spill vs memoria (filas y orden) | oráculo congelado |
| Caos | error de I/O a mitad de partición | limpieza total |
| Bench | join > memoria con presupuesto fijo | sin OOM |

## Observabilidad y compatibilidad

- Métricas: `join_spill_bytes`, `join_partitions`, `join_peak_memory`,
  `join_spill_files`, `join_spill_cleanup_errors`.
- Sin cambio de formato persistido ni ABI; los temporales son efímeros y no
  participan del WAL.
- Feature flag `join-spill`; el camino en memoria queda como default hasta que
  el bench demuestre que no penaliza.

## Estado y desbloqueo

- **Estado**: `proposed/stub`; el join actual sigue en memoria.
- **Bloqueo**: presupuesto de memoria, directorio temporal y recuperación.
- **Para pasar a `accepted`**: Grace join de 2 particiones con equivalencia y
  limpieza verificadas.
