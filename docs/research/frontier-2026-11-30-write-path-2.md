# Frontera: escritura masiva, Arrow y prepared (cierre) — 2026-11-30

> Cierre de los pendientes de SPEC-0211/0212: Node prepared, HNSW por lotes,
> ingesta Arrow y spill JSONL. AST reuse y WASM prepared se evalúan y se
> documentan como no viables en este corte.

## 1. Research SOTA — fuentes leídas

| Fuente | URL | Aporte |
|---|---|---|
| Apache Arrow — Columnar Format | https://arrow.apache.org/docs/format/Columnar.html | `RecordBatch` = arrays de igual longitud; validity bitmap para `NULL`; O(1) random access |
| hnswlib | https://github.com/nmslib/hnswlib | `add_items(data, ids, num_threads)` construye lotes; `init_index(max_elements)` reserva capacidad |
| HNSW (Malkov & Yashunin) | https://arxiv.org/abs/1603.09320 | inserción esperada O(log n); construcción incremental |
| PostgreSQL — Extended Query | https://www.postgresql.org/docs/current/protocol-flow.html | Parse/Bind/Execute separa preparación de ejecución |
| DuckDB — Appender | https://duckdb.org/docs/stable/data/appender.html | ingesta por lotes fuera del parser SQL |
| JSON Lines | https://jsonlines.org/ | un objeto por línea; streaming sin cargar el archivo |
| koffi — output pointers | https://koffi.dev/output | `koffi.out(koffi.pointer(T))` para `out u64` |
| wasm-bindgen | https://rustwasm.github.io/wasm-bindgen/ | módulo stateless salvo estado explícito en JS/Rust |

## 2. Hipótesis por gap

### 2.1 Prepared en Node/WASM

| # | Estrategia | Viable | Coste | Decisión |
|---|---|---|---|---|
| H1 | Node: símbolos + `prepare`/`executePrepared`/`prepareFree` sobre Koffi | sí | bajo | **elegida** |
| H2 | WASM: registro de statements en el módulo | no | alto | el crate es stateless (parse/search puros), sin `Database`/handle |
| H3 | WASM: prepared a nivel de parser (AST JSON) | parcial | medio | no ejecuta SQL; no aporta al cliente actual |

Node quedó implementado y probado con la DLL real. WASM no tiene motor
persistente ni handles: añadir prepared exigiría meter `ruscadb` completo en
WASM (coste/binary size) y un modelo de sesión que hoy no existe.

### 2.2 Reutilización de AST en prepared

| # | Estrategia | Parse por ejecución | Cambio | Riesgo |
|---|---|---|---|---|
| H1 | Renderizar literales + `execute` (actual) | sí | nulo | SQL injection mitigado por escape |
| H2 | AST con `Expr::Param` y sustitución en bind | no | parser + executor + planner | alto: params en WHERE/VALUES/LIMIT/joins |
| H3 | Cache de plan por SQL normalizado con placeholders | no | normalizador + cache key | medio: el AST sigue re-parseándose |

**Decisión:** se implementa H2 para el subconjunto `SELECT`/DML simples con
`$n` o `?` (normalizado a `$n`): el AST se parsea en `prepare` y `bind_statement`
sustituye `Expr::Column("$n")` por literales antes de ejecutar. Joins, agregados,
subconsultas, `ON CONFLICT` y cláusulas no-Expr caen al render de literales H1.
H3 (plan cache normalizado) queda pendiente porque el render de literales cambia
el texto.

### 2.3 Bulk-build HNSW

| # | Estrategia | Complejidad | Memoria | Decisión |
|---|---|---|---|---|
| H1 | `insert_batch` con reserva + inserciones secuenciales | O(n log n) esperado | O(n) | **elegida** |
| H2 | Construcción paralela multi-hilo | O(n log n / P) | O(n) | requiere sincronización y RNG por hilo |
| H3 | NN-descent / graph bulk build | O(n log n) con mejor constante | O(n·M) | investigación; no en este corte |

H1 no cambia la asíntota, pero elimina reallocaciones repetidas y da una
unidad de build por lote. El índice resultante es **equivalente** al de
inserciones individuales (AC-0212-09).

### 2.4 Ingesta Arrow

| # | Estrategia | Formato | Dependencia | Decisión |
|---|---|---|---|---|
| H1 | `Database::insert_arrow_batch(&RecordBatch)` | memoria Arrow | `arrow` ya opcional | **elegida** |
| H2 | Arrow IPC stream/file | bytes IPC | `arrow-ipc` | siguiente ola |
| H3 | Arrow Flight SQL | red | servidor | fuera del core embebido |

H1 mapea `Int64`, `Float64`, `Utf8` y `Boolean`, preserva `NULL` y reutiliza
`insert_many` (un commit/build por lote). Columnas ausentes o tipos
incompatibles fallan antes de insertar.

### 2.5 Spill de lotes

| # | Estrategia | Memoria | Atomicidad | Decisión |
|---|---|---|---|---|
| H1 | JSONL por chunks (`chunk_rows`) en una transacción | O(chunk) + línea | rollback completo | **elegida** |
| H2 | Parser de array JSON en streaming | O(chunk) | rollback | parser propio; más complejo |
| H3 | Insertar sin transacción y reparar | O(chunk) | no atómica | rechazada |

H1 añade `ruscadb_insert_batch_jsonl`: lee un objeto por línea, agrupa
`chunk_rows`, llama a `insert_many` dentro de una transacción y hace rollback
si una línea/chunk falla. El archivo nunca se carga entero.

## 3. Diseño y complejidad

```text
HNSW insert_batch:        O(n log n) esperado, 1 reserva de capacidad
Arrow insert_arrow_batch: O(filas · columnas) + O(insert_many)
JSONL spill:              O(archivo) tiempo, O(chunk_rows) memoria de staging
Prepared Node:            O(1) por ejecución (id opaco; bind en el motor)
AST reuse (H2):           O(parse) en prepare + O(bind·AST) por ejecución (SELECT/DML simples)
```

Invariantes:

- `insert_batch` valida dimensiones antes de tocar el índice.
- Arrow valida esquema/tipo antes de insertar (no deja filas parciales).
- JSONL abre una transacción (o usa la del llamador) y hace rollback ante
  cualquier error; un `out_ids` nulo mantiene memoria O(chunk).

## 4. Gap analysis y no aplicado

| Gap | Acción |
|---|---|
| Node sin prepared | implementado (Koffi + AC-0211-09) |
| WASM sin prepared | no viable: módulo stateless sin `Database` |
| AST reutilizado | implementado para SELECT/DML simples con `$n`/`?`; joins/agregados/subconsultas usan el camino de texto |
| HNSW rebuild por fila | `insert_batch` + un build por lote |
| Arrow sin ingesta | `insert_arrow_batch` (feature `arrow-columnar`) |
| Lotes > memoria | JSONL streaming O(chunk) con rollback |
| Arrow IPC/Flight | fuera de alcance (siguiente ola) |
| HNSW paralelo/NN-descent | fuera de alcance (investigación) |
