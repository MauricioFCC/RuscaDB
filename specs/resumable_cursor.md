---
id: SPEC-0217
feature: resumable_cursor
status: implemented
maturity: real
owner: query-team
appetite_days: 6
boundaries:
  crates: [ruscadb]
  files:
    - crates/ruscadb/src/cursor.rs
    - crates/ruscadb/src/table_api.rs
    - crates/ruscadb/src/lib.rs
    - crates/ruscadb/tests/cursor.rs
  out_of_scope:
    - cursores de JOIN/agregados/ORDER BY/KNN/TRAVERSE
    - protocolo de red o SQL `DECLARE`/`FETCH`
    - persistencia o compartición de cursores entre sesiones
    - fase 2 (locator de página para O(n) total)
fr:
  - { id: FR-0217-01, desc: "Database::cursor fija un snapshot y devuelve un ResultCursor reanudable" }
  - { id: FR-0217-02, desc: "fetch(n) entrega hasta n filas sin materializar el resultado completo" }
  - { id: FR-0217-03, desc: "el cursor respeta LIMIT/OFFSET, max_result_rows y no ve escrituras posteriores" }
  - { id: FR-0217-04, desc: "las formas no streaming (JOIN, agregados, ORDER BY, DISTINCT, ventanas, paths) se rechazan con error accionable" }
nf:
  - { id: NF-0217-01, desc: "memoria O(n) por fetch, no O(total); sin duplicar filas" }
  - { id: NF-0217-02, desc: "fetch repetido es determinista sobre el mismo snapshot y orden físico" }
  - { id: NF-0217-03, desc: "sin unsafe ni dependencias nuevas; docstrings ES y errores tipados" }
acceptance_criteria:
  - id: AC-0217-01
    given: una tabla con 5 filas y un cursor sobre SELECT simple
    when: se hace fetch(2) tres veces y un cuarto fetch
    then: entrega 2+2+1 una sola vez, el cuarto devuelve vacío y el cursor queda terminado
    test: test_ac_0217_01_cursor_fetch
  - id: AC-0217-02
    given: un cursor abierto tras entregar 2 de 3 filas
    when: se insertan filas nuevas y se continúa el fetch
    then: el cursor mantiene el snapshot inicial y no ve la fila nueva
    test: test_ac_0217_02_cursor_snapshot
  - id: AC-0217-03
    given: una tabla con 10 filas, LIMIT 3 OFFSET 2 y otra base con max_result_rows=2
    when: se hace fetch(100)
    then: el primer cursor entrega ids 3,4,5 y el segundo 1,2; ambos terminan en su tope
    test: test_ac_0217_03_cursor_limit_offset_budget
exit_criteria:
  - cargo test -p ruscadb --test cursor
  - cargo test -p ruscadb --all-features
  - cargo fmt --all -- --check
  - cargo clippy -p ruscadb --all-targets --all-features -- -D warnings
  - cargo xtask trace / contract / audit verdes
rollback:
  - eliminar cursor.rs y su export; execute_stream sigue disponible sin cambios
sandbox:
  - cargo test -p ruscadb --test cursor -- --nocapture
---
# SPEC-0217 — Cursores reanudables

## Contexto

`execute_stream` entrega filas con memoria `O(1)`, pero no se puede pausar y
reanudar entre llamadas: el callback vive dentro de una sola ejecución. Un
cliente que pagina resultados debe volver a ejecutar la consulta y descartar
filas (`OFFSET`), o materializar todo el resultado; lo primero es correcto pero
caro y lo segundo rompe la promesa de memoria.

Esta spec implementa un cursor **real**, sin materializar el resultado, fijando
la visibilidad MVCC y conservando una posición lógica. Investigación y fuentes:
`docs/research/frontier-2026-12-02-heavy-gaps.md` (H5), PostgreSQL `DECLARE` y
DuckDB (operadores bloqueantes vs streaming).

## Superficie

- `Database::cursor(query) -> Result<ResultCursor, RuscaError>`.
- `ResultCursor::fetch(&mut Database, max_rows) -> Result<Vec<Row>, RuscaError>`.
- Accesores `query`, `position`, `limit`, `is_finished`.
- Export público `ruscadb::ResultCursor`.

Fuera de alcance: cursores de JOIN/agregados/ORDER BY/KNN/TRAVERSE, SQL
`DECLARE`/`FETCH`, persistencia y compartición entre sesiones. Esas formas
requieren estado de operador o materialización y siguen usando `execute()`.

## Notas de diseño

### Estado del cursor

```rust
pub struct ResultCursor {
    query: String,          // auditoría
    select: Select,         // proyección, offset, límite
    table: TableDef,        // esquema + lista de páginas congelada
    filter: Option<Expr>,   // subconsultas ya materializadas
    snapshot: Snapshot,     // visibilidad fija
    position: usize,        // filas entregadas (después de OFFSET)
    limit: usize,           // min(LIMIT, max_result_rows)
    finished: bool,
}
```

La lista de páginas se congela al abrir el cursor: las páginas nuevas de
inserciones posteriores no entran en el recorrido, y el snapshot las ocultaría
de todos modos. El filtro se materializa una sola vez para no reevaluar
subconsultas en cada `fetch`.

### Algoritmo de `fetch`

1. Si `finished` o `max_rows == 0`, devolver vacío sin avanzar.
2. `target = min(max_rows, limit - position)`.
3. Re-escanear `table.pages` con `heap_for_each`, comprobando el budget de query.
4. Saltar las filas visibles que pasan el filtro hasta `OFFSET + position`.
5. Proyectar hasta `target` filas y cortar el scan.
6. `position += emitidas`; `finished` si se alcanzó `limit` o el heap terminó.
7. Registrar métrica de ejecución y auditoría `cursor_fetch`.

No se guarda ninguna fila entre llamadas: solo la posición. El orden es el
orden físico del heap congelado, por lo que es estable para un mismo snapshot.

### Alternativas descartadas

- **Materializar `Vec<Row>` y paginar en memoria**: viola NF-0217-01 y convierte
  el cursor en un O(total) disfrazado.
- **Guardar el `RowLocator` de la última fila**: exigiría un iterador de heap
  reanudable con estado de página/slot; es la fase 2, no la fase 1.
- **Repetir `execute()` con `OFFSET` creciente**: duplica trabajo y no fija el
  snapshot entre llamadas.

## Complejidad

```text
apertura:  O(|SQL|) + O(catálogo) + O(filtro)
fetch:     O(N) por llamada (re-scan), memoria O(n)
total:     O(N · fetches) en fase 1
fase 2:    O(N) total + O(page) memoria
```

La cota se documenta de forma explícita: no se promete `O(n)` total hasta que
exista el locator reanudable.

## Invariantes

- **I1**: nunca se materializa el resultado completo.
- **I2**: el snapshot no cambia entre `fetch`; las escrituras posteriores no se
  ven.
- **I3**: `LIMIT`, `OFFSET` y `max_result_rows` se aplican una sola vez.
- **I4**: no se duplican ni se saltan filas entre lotes.
- **I5**: `fetch(0)` no avanza y un cursor terminado devuelve vacío.
- **I6**: un error de E/S, budget o evaluación no avanza la posición.

## Riesgos y límites

- **DDL/DROP/VACUUM durante un cursor**: el snapshot fija visibilidad, no el
  esquema ni la reescritura física. La fase 1 asume que no se compacta mientras
  un cursor está abierto; se documentará como precondición del cliente.
- **Coste de re-scan**: `O(N)` por lote. Para lotes pequeños sobre tablas
  grandes, el cliente debe usar lotes grandes o esperar la fase 2.
- **Cursores bloqueantes**: JOIN/agregados/ORDER BY no se soportan; el error
  indica usar `execute()`.

## Fases

1. **Fase 1 (esta spec)**: snapshot + re-scan + límites + tests de aceptación.
2. **Fase 2 (futura)**: iterador de heap reanudable (página/slot) para `O(n)`
   total; requiere contrato de invalidación ante VACUUM.
3. **Fase 3 (futura)**: cursores de operadores bloqueantes con spill (enlaza
   con SPEC-0218) solo si hay demanda medida.

## Evidencia de cierre

- `cargo test -p ruscadb --test cursor`: 3 passed, 0 failed.
- `cargo xtask trace` incluye AC-0217-01/02/03.
- Sin `unsafe`, sin dependencias nuevas, docstrings ES en API pública.

## Observabilidad y compatibilidad

- Auditoría: `cursor` al abrir y `cursor_fetch` en cada lote (acción + query).
- Métricas de ejecución: filas entregadas y nanosegundos por `fetch`.
- La API es aditiva: `execute_stream` y `execute` no cambian.
- No hay cambio de formato persistido ni de ABI.

## Estado

- **Implementada (fase 1)**: snapshot + re-scan + límites + tests.
- **Limitación declarada**: `O(N)` por `fetch`; no se promete `O(n)` total.
- **Siguiente**: fase 2 con locator de página/slot y contrato de invalidación
  ante VACUUM.
