---
id: SPEC-0222
feature: architecture_size_reduction
status: proposed
maturity: placeholder
owner: architecture-team
appetite_days: 15
boundaries:
  crates:
    - ruscadb
    - ruscadb-ffi
    - ruscadb-query
    - ruscadb-wal
    - ruscadb-wasm
    - ruscadb-ai
    - ruscadb-btree
    - ruscadb-fvs
    - ruscadb-multimodal
    - ruscadb-ts
    - ruscadb-txn
    - xtask
  files:
    - size-baseline.txt
    - architecture.toml
    - crates/ruscadb-ffi/src/lib.rs
    - crates/ruscadb/src/table_api.rs
    - crates/ruscadb-query/src/parser.rs
    - crates/ruscadb-wal/src/lib.rs
    - crates/ruscadb/src/indexes.rs
  out_of_scope:
    - cambiar comportamiento, semantica SQL, formato persistido ni ABI
    - anadir dependencias, unsafe o features nuevas
    - reescribir algoritmos (solo extraccion mecanica de modulos)
    - bajar el umbral global de 800 lineas (decision separada)
fr:
  - { id: FR-0222-01, desc: "cada fichero del baseline > 800 se divide en submodulos cohesivos hasta quedar <= umbral, y su entrada se rebaja con `cargo xtask check-size --update` en el mismo cambio" }
  - { id: FR-0222-02, desc: "la extraccion es mecanica: firmas publicas intactas; cualquier `pub` que pase a `pub(crate)`/`pub(super)` se justifica en el mensaje y en el diff" }
  - { id: FR-0222-03, desc: "el orden es por riesgo/retorno: P0 ffi+table_api, P1 query+wal, P2 resto del core, P3 crates pequenos y xtask" }
  - { id: FR-0222-04, desc: "un fichero que no se pueda dividir sin cambio de comportamiento se documenta en la seccion 'No viable' con la medicion y conserva su presupuesto congelado" }
nf:
  - { id: NF-0222-01, desc: "equivalencia funcional: mismas suites y tests activos; sin tests borrados, ignorados ni relajados" }
  - { id: NF-0222-02, desc: "sin dependencias ni unsafe nuevos; 0 cambios de formato persistido o de contrato C-ABI" }
  - { id: NF-0222-03, desc: "docstrings ES en los modulos extraidos; errores WHAT+WHY+WHERE; sin `unwrap`/`expect` nuevos en produccion" }
  - { id: NF-0222-04, desc: "cada corte deja `check-size` verde y el baseline solo baja; un fichero nuevo > 800 exige justificacion explicita" }
acceptance_criteria:
  - id: AC-0222-01
    given: un fichero del baseline (p. ej. ruscadb-ffi/src/lib.rs con 2829 lineas)
    when: se extraen sus clusters cohesivos a submodulos y se regenera el baseline
    then: "`cargo xtask check-size` lo reporta <= 800 y `size-baseline.txt` ya no lo lista (o lista un valor menor)"
  - id: AC-0222-02
    given: el corte aplicado
    when: se ejecuta la suite completa y se revisa el diff de firmas publicas
    then: "0 fallos, mismos tests activos y el diff de lineas `pub` no elimina ni cambia firmas publicas"
  - id: AC-0222-03
    given: los submodulos extraidos
    when: se ejecutan `audit`, `trace` y `contract`
    then: "0 ACs sin prueba, 0 marcas `todo!`/`unimplemented!` y los ACs existentes siguen trazados"
  - id: AC-0222-04
    given: el arbol tras el corte
    when: se ejecutan `check-architecture` y `check-unsafe`
    then: "0 ciclos, 0 aristas prohibidas y 0 usos de unsafe sobre presupuesto"
  - id: AC-0222-05
    given: el corte cerrado
    when: se ejecuta `python scripts/check_docs.py`
    then: "documentacion de arquitectura/verificacion actualizada y 0 incidencias de enlaces o rutas"
  - id: AC-0222-06
    given: un fichero marcado como no viable
    when: se cierra el corte
    then: "la seccion 'No viable' cita la medicion y el motivo, y el presupuesto no crece"
exit_criteria:
  - cargo xtask check-size
  - cargo test --workspace --all-features --locked
  - cargo fmt --all -- --check
  - cargo clippy --workspace --all-targets --all-features -- -D warnings
  - cargo xtask check-architecture
  - cargo xtask check-unsafe
  - cargo xtask check-specs
  - cargo xtask trace
  - cargo xtask contract
  - cargo xtask audit
  - python scripts/check_docs.py
rollback:
  - revertir el corte de modulos y restaurar la entrada del baseline; el formato persistido y el ABI no cambian, asi que no hay migracion de datos
sandbox:
  - cargo xtask check-size --update
  - cargo test --workspace --all-features --locked
---

# Spec SDD - Reduccion de tamano por fichero (SPEC-0222)

## Outcome medible

Reducir por debajo de 800 lineas los 21 ficheros que `SPEC-0214` congelo en
`size-baseline.txt`, empezando por `ruscadb-ffi/src/lib.rs` (2829) y
`ruscadb/src/table_api.rs` (2657). Cada corte es **mecanico** (extraccion de
submodulos cohesivos), conserva la API publica y el comportamiento, y rebaja el
presupuesto en el mismo cambio. El resultado es un arbol navegable, con tests y
gates verdes, sin deuda de tamano nueva.

## Contexto (RSF)

`SPEC-0214` introdujo el ratchet `cargo xtask check-size` y congelo 21 de los 171
ficheros `.rs` de `crates/*/src` por encima de 800 lineas (12 %). El gate solo
impide crecer: no reduce. La medicion real esta en `size-baseline.txt` y en
`docs/research/frontier-2026-12-02-architecture-audit.md`.

El primer corte del equipo (rama de gaps) extrae `hnsw/bulk.rs` de `hnsw.rs`
para respetar el ratchet y confirma el patron: el fichero padre queda como
registro y el cluster extraido se prueba con las suites existentes. Esta spec
generaliza ese patron y fija el orden, los gates y el oraculo de equivalencia.

## Orden de corte (fases)

| Fase | Ficheros | Lineas | Criterio |
|---|---|---:|---|
| P0 | `ruscadb-ffi/src/lib.rs` | 2829 | superficie ABI: extraer prepared, batch, columnar y backup sin tocar simbolos |
| P0 | `ruscadb/src/table_api.rs` | 2657 | DDL/DML/SELECT/stream: extraer ejecutores y helpers de tabla |
| P1 | `ruscadb-query/src/parser.rs` | 1997 | extraer por familia (DDL/DML/SELECT/expresiones) |
| P1 | `ruscadb-wal/src/lib.rs` | 1825 | extraer frame, replay y recuperacion |
| P1 | `ruscadb/src/indexes.rs` | 1470 | extraer por tipo de indice |
| P1 | `ruscadb-query/src/ast.rs` | 1434 | extraer nodos por categoria |
| P1 | `ruscadb-query/src/lib.rs` | 1305 | dejar registro y `pub use` |
| P2 | `ruscadb-multimodal/src/lib.rs` | 1301 | extractores por modalidad |
| P2 | `ruscadb/src/database.rs` | 1266 | apertura, catalog y ciclo de vida |
| P2 | `ruscadb-wasm/src/lib.rs` | 1163 | bindings por area (parser, HNSW, FTS, crypto) |
| P2 | `ruscadb-fvs/src/lib.rs` | 1100 | filtros y search |
| P2 | `ruscadb/src/columnar.rs` | 1079 | codificacion y lectura |
| P2 | `ruscadb/src/catalog.rs` | 1049 | DDL de catalogo y persistencia |
| P3 | `ruscadb-ai/src/lib.rs` | 993 | embeddings y utilidades |
| P3 | `ruscadb-btree/src/lib.rs` | 985 | nodos, split/merge y busqueda |
| P3 | `ruscadb/src/heap.rs` | 943 | pagina, slot y recorrido |
| P3 | `ruscadb-txn/src/lib.rs` | 903 | snapshot, conflicto y commit |
| P3 | `ruscadb/src/ivf_pq.rs` | 883 | entrenamiento y busqueda |
| P3 | `ruscadb-ts/src/lib.rs` | 849 | series y compresion |
| P3 | `xtask/src/main.rs` | 1276 | subcomandos por modulo |
| P3 | `xtask/src/guards.rs` | 1091 | guards por familia |

Cada fila es un entregable independiente: un corte, un commit, una rebaja del
baseline. No se abre un corte nuevo hasta que el anterior tenga los gates
verdes. El orden puede ajustarse si una dependencia lo exige, pero P0 no se
paraleliza con P1.

## Estrategia de extraccion

1. **Medir y congelar**: guardar la salida de `cargo xtask check-size` y las
   suites que cubren el fichero antes de tocar codigo.
2. **Identificar clusters**: funciones y tipos que comparten estado o proposito
   (p. ej. en `table_api`: DDL, DML, SELECT, streaming, helpers de proyeccion).
3. **Extraer a `src/<area>/<cluster>.rs`**: el padre declara `mod` y reexporta
   solo lo publico; los helpers privados pasan a `pub(super)`/`pub(crate)`.
4. **No cambiar firmas publicas**: si un `pub` debe bajar de visibilidad, se
   justifica (no era API real) y se anota en el commit.
5. **Probar**: las suites existentes deben pasar sin cambios; si un cluster no
   tiene cobertura directa, se anade una prueba del comportamiento movido.
6. **Rebajar**: `cargo xtask check-size --update` en el mismo commit; el gate
   rechaza cualquier subida.
7. **Documentar**: fila en `CHANGELOG.md` y actualizacion de
   `docs/verification.md`/`docs/architecture.md` si cambia el mapa de modulos.

## Invariantes

- **I1**: mismo comportamiento observable y mismos tests activos.
- **I2**: API publica intacta (firmas y simbolos C-ABI incluidos).
- **I3**: sin dependencias, `unsafe`, features ni cambios de formato.
- **I4**: el baseline solo baja; ningun fichero nuevo supera 800 sin
  justificacion.
- **I5**: cada modulo extraido tiene docstrings ES y errores accionables.

## Riesgos

- **Acoplamiento oculto**: mover un helper puede obligar a exponer estado
  privado. Si aparece, se resuelve con un tipo/parametro explicito, no con
  `pub(crate)` indiscriminado.
- **Cobertura insuficiente**: el corte puede revelar ramas sin prueba. Se anade
  la prueba antes de mover, no despues.
- **Churn de revision**: cortes grandes son dificiles de revisar. Un fichero
  por commit; P0 puede dividirse en subcortes (prepared, batch, backup).
- **Regresion de rendimiento**: la extraccion no debe cambiar el codigo caliente;
  si un `#[inline]` o una copia desaparece, se mide con el bench existente.
- **Falsa sensacion de cierre**: bajar lineas no es un fin; la spec no autoriza
  reescrituras ni mejoras funcionales encubiertas.

## No viable (se documenta al cerrar cada corte)

Un fichero puede quedar por encima de 800 si dividirlo exige cambiar la
semantica o el ABI (p. ej. una superficie FFI que debe permanecer en un unico
`lib.rs` por el layout de simbolos). En ese caso:

1. Se documenta aqui la medicion y el motivo medido.
2. Se conserva el presupuesto actual (no crece).
3. Se abre una spec hija si la solucion real es un cambio de contrato.

## Plan de verificacion

| Nivel | Prueba | Gate |
|---|---|---|
| Unidad | suites del crate afectado | `cargo test -p <crate> --all-features` |
| Integracion | `cargo test --workspace --all-features --locked` | 0 fallos, mismos tests |
| Arquitectura | `check-architecture`, `check-unsafe`, `check-size` | verde |
| SDD | `check-specs`, `trace`, `contract`, `audit` | verde |
| Docs | `python scripts/check_docs.py` | 0 incidencias |
| API | diff de lineas `pub` y simbolos C-ABI | sin cambios no justificados |

## Estado

- **Propuesta**: pendiente de implementacion por el equipo de RuscaDB.
- **Primer paso**: P0 `ruscadb-ffi/src/lib.rs` (subcorte prepared + batch) y
  `ruscadb/src/table_api.rs` (DDL/DML/SELECT), con la medicion antes/despues.
- **Cierre**: la spec pasa a `implemented`/`real` solo cuando los 21 ficheros
  esten en presupuesto o justificados en "No viable", con todos los gates
  verdes y el baseline rebajado.
