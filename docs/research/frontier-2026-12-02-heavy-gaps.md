# Frontier research — gaps pesados de RuscaDB (2026-12-02)

> Alcance: decidir viabilidad y estado del arte **antes** de implementar los
> gaps pesados registrados: WASM prepared, HNSW paralelo/NN-descent, cursores
> reanudables, spill de hash join, Arrow Flight, adapters externos y auditoría
> PQC. Cada propuesta se contrasta con una fuente primaria y termina en una
> decisión KISS: implementar ahora, implementar por fases o dejar spec
> `proposed/stub` con motivo.

## Método

1. Auditar el código real (no el roadmap): `ruscadb-wasm` stateless, HNSW
   secuencial, `execute_stream` sin estado, hash join en memoria, Arrow IPC sin
   red.
2. Leer fuentes primarias (papeles, documentación de motores y especificaciones)
   y extraer el patrón que usan sistemas en producción.
3. Formular ≥3 hipótesis por gap y descartar las que no cumplen
   `Δquality > 0 ∧ Δcost < 0` o exigen infraestructura fuera del core embebido.
4. Congelar el oráculo y el gate de cada fase en la spec correspondiente.

## Fuentes leídas

| Fuente | URL | Qué aporta |
|---|---|---|
| HNSW (Malkov & Yashunin, 2016/2018) | https://arxiv.org/abs/1603.09320 | Construcción incremental por capas, complejidad logarítmica, selección de vecinos, distribución exponencial de niveles |
| hnswlib README | https://raw.githubusercontent.com/nmslib/hnswlib/master/README.md | `add_items(num_threads)`, seguridad de hilos (add vs query), `ef_construction`, actualizaciones, recall |
| NN-Descent (Dong, Moses & Li, WWW 2011) | https://dl.acm.org/doi/10.1145/1963405.1963487 | Construcción aproximada de k-NN graph por joins locales iterativos; paralelizable por lotes |
| PostgreSQL — Resource Consumption | https://www.postgresql.org/docs/current/runtime-config-resource.html | `work_mem`, `hash_mem_multiplier`, `temp_file_limit`, spill de hash/sort, memoria por operador |
| PostgreSQL — DECLARE | https://www.postgresql.org/docs/current/sql-declare.html | Cursores con snapshot, `FETCH`, `SCROLL`, sensibilidad y ciclo de vida |
| DuckDB — Tuning workloads | https://duckdb.org/docs/2.0/guides/performance/how_to_tune_workloads.html | Spill a `temp_directory`, operadores bloqueantes, paralelismo por row groups, prepared statements |
| Arrow Flight RPC | https://arrow.apache.org/docs/format/Flight.html | `GetFlightInfo`/`DoGet`/`DoPut`, streaming de `RecordBatch`, tickets opacos |
| Arrow Flight SQL | https://arrow.apache.org/docs/format/FlightSql.html | Prepared statements con handles opacos, `GetSchema`, sesiones, metadata |
| PGlite | https://pglite.dev/ | Postgres completo en WASM (<3 MB gzip), VFS `memory://`, `idb://`, `file://`, protocolo extendido con parámetros |
| PGlite API | https://pglite.dev/docs/api | `.query(sql, params)` usa extended query protocol; `describeQuery`; handles de sesión |

## Hipótesis y veredicto

### H1 — WASM prepared: motor completo en WASM con VFS

**Hipótesis**: se puede portar el `Database` de la fachada a `wasm32` con un VFS
en memoria/IndexedDB y exponer `prepare/execute` con handles, igual que PGlite.

**Evidencia**: PGlite demuestra que un motor SQL completo puede correr en WASM
con VFS (`memory://`, `idb://`) y protocolo extendido con parámetros; el coste
es un binario grande y una capa de sistema de archivos. RuscaDB hoy no tiene VFS
abstracto ni `Database` en `ruscadb-wasm`; el crate solo enlaza parser, HNSW,
FTS y crypto.

**Veredicto**: **no en este corte**. Requiere (a) VFS abstracto, (b) `Database`
sin `std::fs`, (c) handles de sesión y LRU. Es un proyecto de 12+ días, no un
cambio KISS. SPEC-0215 queda `proposed/stub` con contrato completo.

### H2 — WASM prepared: prepared "stateless" sobre parser

**Hipótesis**: se puede preparar guardando solo el AST en JS y ejecutar contra
funciones puras existentes.

**Evidencia**: el módulo actual no ejecuta SELECT relacionales: no tiene
`Database`, catálogo, heap ni MVCC. Guardar el AST sin executor no ejecuta
ninguna sentencia; sería una API que aparenta prepared pero no entrega filas.

**Veredicto**: **descartada**. Viola el principio de no simular gaps con
materialización/APIs vacías.

### H3 — HNSW paralelo: inserts concurrentes con locks

**Hipótesis**: paralelizar `insert_impl` con un lock por nodo o por capa.

**Evidencia**: hnswlib soporta `add_items(num_threads)` y declara seguridad
entre `add_items`, pero no con `knn_query`; la construcción concurrente modifica
vecinos de nodos existentes y el orden de inserción cambia el grafo. Sin un
oráculo de recall y determinismo, el resultado es irreproducible.

**Veredicto**: **no como primera opción**. Puede servir para batch grande con
gate de recall, pero no es KISS ni determinista. SPEC-0216 lo contempla como
fase avanzada.

### H4 — HNSW bulk: shards + merge determinista

**Hipótesis**: construir P subgrafos independientes y fusionarlos.

**Evidencia**: el paper HNSW describe una estructura jerárquica incremental;
el merge de shards introduce aristas entre shards que no existían y puede
degradar recall. NN-Descent ofrece una alternativa: construir un k-NN graph por
joins locales iterativos, que sí es paralelizable por lotes y luego asignar
niveles HNSW.

**Veredicto**: **viable por fases**, pero con más riesgo que el cursor. SPEC-0216
recomienda NN-Descent para bulk y deja el merge como fallback medido.

### H5 — Cursores reanudables: snapshot + re-scan acotado

**Hipótesis**: un cursor real puede implementarse fijando snapshot y
re-escaneando el heap con una posición, sin materializar el resultado.

**Evidencia**: PostgreSQL `DECLARE` fija un cursor y `FETCH` entrega lotes;
DuckDB documenta operadores bloqueantes y spill, pero un `SELECT` simple no
necesita materializar. RuscaDB ya tiene `snapshot()`, `heap_for_each`,
`is_visible`, `keeps_row` y `project_row`, exactamente las piezas de un cursor
no materializado.

**Veredicto**: **implementar ahora (fase 1)**. Coste `O(N)` por `fetch`,
memoria `O(n)`; se documenta y se deja fase 2 con locator para `O(n)` total.
No se usa `Vec<Row>` del resultado completo.

### H6 — Spill de hash join: Grace/hybrid con temporales

**Hipótesis**: derivar a disco cuando el build side excede `max_memory_bytes`.

**Evidencia**: PostgreSQL usa `work_mem`/`hash_mem_multiplier` y
`temp_file_limit`; DuckDB usa `temp_directory` y soporta operadores bloqueantes
mayores que memoria. El patrón es estándar, pero exige particionado, merge
estable, limpieza RAII y recuperación ante error.

**Veredicto**: **spec completa, implementación pendiente**. Es un cambio de
motor con I/O temporal; no se debe improvisar.

### H7 — Arrow Flight y adapters externos

**Hipótesis**: añadir Flight/Flight SQL, pgwire TCP, KMS/HSM, OTLP HTTP, S3 y
ONNX al core.

**Evidencia**: Flight y Flight SQL estandarizan RPC y prepared statements con
handles opacos; PGlite demuestra que un motor embebido puede exponer protocolo,
pero como capa separada. El core de RuscaDB es embebido y sin red por diseño.

**Veredicto**: **solo como features opcionales, off por defecto**, con
fail-closed y sin credenciales en repo. SPEC-0219/0220 quedan `proposed/stub`.

## Gap analysis

| Gap | Estado real hoy | Qué falta | Decisión |
|---|---|---|---|
| WASM prepared | Parser/HNSW/FTS puros, sin `Database` | VFS + motor en WASM + sesión/LRU | SPEC-0215 `proposed/stub` |
| HNSW paralelo/NN-descent | `insert_batch` secuencial | bulk paralelo determinista + gate recall | SPEC-0216 `proposed/stub` |
| Cursores reanudables | `execute_stream` sin pausa | snapshot + posición + `fetch(n)` | **SPEC-0217 implementada** |
| Spill hash join | `HashMap` en memoria | presupuesto + particiones + cleanup | SPEC-0218 `proposed/stub` |
| Arrow Flight | IPC stream/file | servidor/cliente Flight + TLS/auth | SPEC-0219 `proposed/stub` |
| Adapters externos | codecs/puertos parciales | transporte/servicio real opt-in | SPEC-0220 `proposed/stub` |
| Auditoría PQC | ML-KEM con KAT, off por defecto | auditoría externa + remediación | SPEC-0221 `proposed/stub` |

## Diseño aplicado al cursor (fase 1)

```text
cursor(query):
  parse → reject_non_streamable → snapshot → catálogo → filtro materializado
  guarda table.pages (lista congelada), position=0, limit=min(LIMIT, max_result_rows)

fetch(n):
  re-escanea table.pages con snapshot
  salta offset + position filas que pasan filtro
  proyecta hasta n filas
  position += emitidas; finished si position >= limit o el heap terminó
```

Invariantes:

- No se materializa el resultado completo; memoria `O(n)` por lote.
- Las escrituras posteriores no son visibles: snapshot MVCC fijo.
- `LIMIT`, `OFFSET` y `max_result_rows` se aplican una sola vez.
- El orden es el orden físico estable del heap congelado al abrir.
- `fetch(0)` no avanza; un cursor terminado devuelve vacío.

Complejidad:

```text
fase 1: tiempo O(N) por fetch (re-scan), memoria O(n)
fase 2: tiempo O(n) total con locator de página, memoria O(page)
```

## Lo que NO se hace (y por qué)

- No se simula WASM prepared con un AST sin executor.
- No se simula un cursor materializando `Vec<Row>`.
- No se activa Flight/pgwire/KMS/S3/ONNX por defecto: superficie de red y
  credenciales fuera del core embebido.
- No se declara HNSW paralelo sin benchmark N/2N/4N y recall medido.
- No se declara spill de join sin test de equivalencia contra el camino en
  memoria y limpieza de temporales.

## Riesgos transversales

1. **Determinismo**: HNSW y spill dependen de orden/partición; el oráculo debe
   congelarse antes de optimizar.
2. **Memoria**: cualquier atajo que acumule filas rompe la promesa de streaming.
3. **Superficie**: red/TLS/credenciales solo en features opt-in y fail-closed.
4. **Compatibilidad**: ABI y formato persistido son aditivos; no se rompe el
   release publicado.
5. **Evidencia**: sin `pytest`/`cargo test`, benchmark y gate de trace, una spec
   no se marca `implemented`.
