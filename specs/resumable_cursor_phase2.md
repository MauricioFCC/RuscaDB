---
id: SPEC-0222
feature: resumable_cursor_phase2
status: implemented
maturity: real
owner: query-team
appetite_days: 3
boundaries:
  crates: [ruscadb]
  files:
    - crates/ruscadb/src/cursor.rs
    - crates/ruscadb/src/heap.rs
    - crates/ruscadb/tests/cursor_phase2.rs
  out_of_scope:
    - cursores de JOIN/agregados/ORDER BY
    - persistencia de cursor entre sesiones
    - invalidación por VACUUM concurrente
fr:
  - { id: FR-0222-01, desc: "el cursor conserva el último RowLocator entregado y reanuda desde ahí" }
  - { id: FR-0222-02, desc: "heap_for_each_from salta página/slot ya consumidos sin re-escanear desde el inicio" }
  - { id: FR-0222-03, desc: "se conservan snapshot, LIMIT/OFFSET, filtro y proyección de la fase 1" }
nf:
  - { id: NF-0222-01, desc: "coste O(n) total para n filas y lotes de tamaño fijo; memoria O(lote)" }
  - { id: NF-0222-02, desc: "sin duplicados ni huecos al reanudar; determinista sobre el snapshot" }
acceptance_criteria:
  - id: AC-0222-01
    given: una tabla de 5 filas y un cursor
    when: se hace fetch(2) tres veces
    then: entrega 2+2+1 sin duplicados y termina
    test: test_ac_0222_01_cursor_phase2_batches
  - id: AC-0222-02
    given: un cursor con LIMIT/OFFSET
    when: se reanuda en varios lotes
    then: respeta el offset una sola vez y el tope total
    test: test_ac_0222_02_cursor_phase2_offset_limit
  - id: AC-0222-03
    given: un cursor abierto y una inserción posterior
    when: se reanuda
    then: mantiene el snapshot y no reinicia el recorrido
    test: test_ac_0222_03_cursor_phase2_snapshot
exit_criteria:
  - cargo test -p ruscadb --test cursor --test cursor_phase2
  - cargo xtask trace / contract / audit verdes
rollback:
  - eliminar heap_for_each_from y los campos last/pending_offset; cursor fase 1 sigue
sandbox:
  - cargo test -p ruscadb --test cursor_phase2 -- --nocapture
---
# SPEC-0222 — Cursores reanudables fase 2

## Contexto

La fase 1 de SPEC-0217 re-escanea el heap desde el inicio en cada `fetch`, con
coste `O(N)` por lote. La fase 2 conserva el `RowLocator` de la última fila
entregada y reanuda en `(página, slot)`, reduciendo el coste total a `O(n)`.

## Diseño

- `RowLocator = (PageId, u32)` ya existe en el heap.
- `heap_for_each_from(database, table, start, visit)` salta páginas anteriores
  y slots `<= start.slot`; el resto del recorrido es idéntico a `heap_for_each`.
- `ResultCursor` guarda `last: Option<RowLocator>` y `pending_offset`.
- El primer `fetch` consume `OFFSET`; los siguientes no lo repiten.
- Si la página del locator no pertenece a la lista congelada (DDL/VACUUM), el
  cursor no entrega filas: se invalida de forma conservadora.

## Complejidad

```text
fase 1: O(N) por fetch, O(n) memoria
fase 2: O(n) total para n filas, O(lote) memoria
```

## Invariantes

- Mismo snapshot y misma proyección/filtro que la fase 1.
- Sin duplicados ni huecos entre lotes.
- `LIMIT`/`OFFSET` se aplican una sola vez.
- `fetch(0)` no avanza; un cursor terminado devuelve vacío.

## Evidencia

- `crates/ruscadb/tests/cursor_phase2.rs`: 3 ACs.
- `cargo test -p ruscadb --test cursor --test cursor_phase2`.
