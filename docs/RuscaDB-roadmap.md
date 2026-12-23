# RuscaDB — Hoja de Ruta de Diseño (v1.0)

> Base de datos **embebida (in-process)**, **multi-modelo** (relacional, documentos,
> grafos, vectores, time-series) y **multimodal** (imágenes, audio, video, texto).
> Core en **Rust**. Metodología **SDD/SDAD + TDD adversarial + mutation testing**.
>
> Este documento es la **fuente de verdad de diseño** (spec-first): el código se
> deriva de aquí. Identificadores en inglés; documentación en español.
>
> **Estado vigente (2026-12-23).** 260 specs (259 implementadas + 1 propuesta) y 883 ACs trazados;
> cobertura local core 84.9 % / txn 97.0 % / wal 94.0 %. Este documento conserva
> el diseño y el historial de olas; **no duplica el estado**. Fuentes canónicas:
> [specs-index](specs-index.md) · [madurez](RuscaDB-maturity.md) ·
> [gaps](RuscaDB-gap-register.md) · [verificación](verification.md) ·
> [CHANGELOG](../CHANGELOG.md).

**Contenido**

1. [Resumen ejecutivo](#0-resumen-ejecutivo) · [Visión](#1-visión-y-alcance) ·
   [Metodología](#2-metodología-sddsdad--tdd-adversarial--mutation)
2. [Investigación](#3-investigación-de-frontera-rsffrs--evidencia) ·
   [Arquitectura](#4-arquitectura) · [Storage](#5-storage-engine-y-gestión-transaccional)
3. [Seguridad](#6-seguridad-y-hardening) · [Verificación](#7-estrategia-de-verificación-y-calidad) ·
   [Fases](#8-hoja-de-ruta-por-fases) · [Riesgos](#9-registro-de-riesgos-técnicos)
4. [Referencias](#10-referencias-canon-rsffrs) · Historial de olas (9–21) ·
   [Estado actual](#estado-actual-2026-12-23)

---

## 0. Resumen ejecutivo

RuscaDB es «SQLite pero para IA, grafos y multimedia»: se enlaza **dentro del
proceso** de la aplicación anfitriona (sin servidor, sin red, sin daemon) y
expone **un solo directorio de base de datos** que almacena y consulta los cinco
modelos con un único lenguaje (SQL extendido tipo SurrealQL).

**Postura por defecto (tradeoffs aceptados):**

- **Durabilidad sin servidor** (WAL global + group commit) por encima de la
  latencia p50 pura.
- **Recall vectorial** (HNSW + PQ con filtrado híbrido iFVS) por encima del
  footprint mínimo.
- **Seguridad release-blocking**: no se libera un MVP que procese archivos de
  terceros sin el modelo de amenazas y la política de `unsafe` de §6.

**Stack frontier 2026 (veredictos únicos, §3 y §4):** PagedFile + heap slotted
propios (buffer pool LRU-K, ADR-014), **RQL propio** (parser/executor
hand-written; DataFusion solo spike opcional, ADR-013), **HNSW/IVF + iFVS**
(vectorial), **embeddings locales propios** (ADR-016), WAL propio + **MVCC**,
**B+tree propio** (ADR-015), bindings C-FFI / ctypes / koffi / WASM.

**Garantía de calidad:** mutation score ≥ 70 % para merge y ≥ 85 % nightly,
0 pérdida de commits ack'd tras crash, recall@10 ≥ 0.95.

---

## 1. Visión y alcance

### 1.1 Objetivo

Construir un motor de datos embebido que unifique, en un solo archivo/carpeta y
un solo query language, lo que hoy exige apilar 3–4 sistemas (SQLite +
Elasticsearch + Pinecone/Qdrant + Neo4j) y sincronizarlos a mano.

### 1.2 Dentro del alcance (IN)

- 5 modelos: relacional, documental (JSON), grafo, vectorial, time-series.
- Multimodal: blobs de imagen/audio/video + embeddings nativos.
- Transacciones ACID multi-capa, MVCC snapshot isolation.
- Índices: B+tree, JSON path, CSR de grafo, HNSW, full-text BM25.
- Bindings Python, Node.js, WASM y C-FFI.
- Inferencia local opcional (CLIP/Whisper/e5) para vectorizar en la ingesta.

### 1.3 Fuera del alcance (OUT)

- Entrenamiento de modelos. Servidor/replicación distribuida. Red.
- Serializabilidad estricta por defecto (SSI opcional a futuro).
- GPU cluster / multi-nodo (fase posterior al MVP).

### 1.4 No objetivos

- No forzar DataFusion en el runtime: el SQL extendido (RQL) es propio y
  DataFusion queda como spike opcional probado (ADR-001 → ADR-013).
- No depender de un formato columnar externo (Lance/Arrow): el layout físico
  es propio (ADR-002 → ADR-014).
- No enlazar motores C++ (RocksDB, redb) ni runtimes de IA pesados (Candle,
  ONNX): K/V, índices y embeddings en Rust nativo propio (ADR-003/005 →
  ADR-015/016).

---

## 2. Metodología: SDD/SDAD + TDD adversarial + mutation

> Canon: SDAD (arXiv:2608.20341), AdverTest (arXiv:2602.08146), MutGen
> (arXiv:2506.02954). Skills: `atdd-spec`, `agent-rigor`, `rust-lang`,
> `architecture`, `security-audit`.

### 2.1 Ciclo Spec → Test → Code → Refactor (SDAD)

```
intent capture → specs/<feature>.md (machine-readable) → agentic synthesis
   → 3 verification agents independientes → human sign-off → merge
```

| Fase | Entrada | Salida | Gate |
|---|---|---|---|
| 1. Intent capture | issue/pitch del PM | borrador de spec | — |
| 2. Spec machine-readable | borrador | YAML + FR/NF + AC + exit + rollback | **G0** humano aprueba spec |
| 3. Agentic synthesis | spec + `failing_test` (RED) | diff de implementación | **G1** RED real (falla por assert) |
| 4. Verificación multi-agente | diff + spec | 3 veredictos | **G2** spec-conformance + adversarial + security |
| 5. Human sign-off | evidencia agregada | merge | **G3** T1+T2 verde + trazabilidad |

**Regla de oro:** nada entra a `main` sin T1 verde ∧ T2 verde ∧ spec trazada ∧
0 mutantes vivos reales en el diff ∧ `unsafe` con `// SAFETY:`.

### 2.2 Artefacto `specs/<feature>.md`

```yaml
---
id: SPEC-0002
feature: wal_durability
status: accepted              # draft|accepted|implemented|verified|rolled_back
owner: storage-team
appetite_days: 10             # Shape Up: tiempo fijo, scope variable
boundaries:
  crates: [ruscadb-storage, ruscadb-core]
  out_of_scope: [network, bindings]
fr:
  - { id: FR-0002-01, desc: "cada COMMIT emite un registro WAL con CRC32C" }
  - { id: FR-0002-02, desc: "fsync obligatorio antes de ack al caller" }
nf:
  - { id: NF-0002-01, desc: "commit P99 < 5 ms en NVMe" }
  - { id: NF-0002-02, desc: "recovery < 1 s por GB de WAL" }
acceptance_criteria:
  - id: AC-0002-01
    given: una base con un COMMIT confirmado
    when: el proceso es terminado con SIGKILL
    then: al reopen, la fila existe y su checksum valida
    test: test_ac_0002_01_wal_durability_after_restart
  - id: AC-0002-02
    given: un WAL con un registro truncado
    when: se invoca recovery
    then: el registro se descarta sin corromper el prefijo válido
    test: test_ac_0002_02_wal_recovery_truncated_tail
exit_criteria:
  - nextest --workspace verde
  - mutation score del diff >= 70%
  - T2 spec_fidelity >= 0.90
rollback:
  - sin flag de compatibilidad: el WAL es unico (frames CRC32C); revertir el diff
  - down-migration: no aplica (no hay formato v2)  # corrige ref rota (retro 2026-10-12)
sandbox:
  - cargo nextest run -p ruscadb-wal
---
```

Reglas: **1 AC = 1 criterio atómico** (sin «y/o»), cada AC tiene test nominal y
anotación `#[test] // @spec AC-xxxx`, `exit_criteria` con umbrales numéricos,
`rollback` obligatorio (SBX).

### 2.3 Contrato ejecutable (`skill_contract`)

La spec se compila a un contrato JSON con pre/postcondiciones y `failing_test`.
El harness **rechaza la fase** si: (1) el `failing_test` no existe; (2) ya pasa
en el estado base (test decorativo, no hay RED); (3) tras la síntesis alguna
postcondición no se cumple (bloqueo False-DONE / SPE).

### 2.4 TDD adversarial (AdverTest) aplicado a Rust

```
 T-generator (LLM)  ──tests──►  cargo-mutants (M-generator)  ──survivors──►
      ▲                                                              │
      └────────── MutGen: inyecta diff de survivors en el prompt ◄───┘
```

- **T-generator** escribe/endurece tests contra los huecos.
- **M-generator** (`cargo-mutants` v27.x) genera mutantes context-aware con
  `--in-diff --shard k/n --in-place --baseline=skip`.
- Los **supervivientes son señal**: se clasifican (equivalente / falta de assert
  / falta de branch / oráculo débil / dead code) y se realimentan (MutGen).
- Objetivo de mejora: **+8–9 pp de mutation score por ciclo** de endurecimiento.

### 2.5 Métricas SDAD

| Métrica | Definición | Objetivo |
|---|---|---|
| Ambiguity Tax | horas de rework por ambigüedad / total | < 5 % |
| Spec Fidelity | AC implementados conforme a texto / total (LLM-judge) | ≥ 0.90 |
| SER (Spec Execution Rate) | AC que pasan / total | 1.00 antes de sign-off |
| TCI_agentic | tareas sin intervención humana / intentadas | ≥ 0.80 (trend ↑) |

### 2.6 Retrospectiva de frontera (cada 3 refactors, cadencia mínima)

Cada **3 specs/refactors cerrados** se detiene el ciclo para una retrospectiva
de frontera corta (RSF/FRS reaplicado): parar ANTES de que un desvío se vuelva
tedioso de corregir, comprobando tres cosas con evidencia:

1. **¿Salió una forma nueva de hacerlo?** — estado del arte 2026: la tabla §3
   se revisita y se actualiza con fuente + fecha (papers, benchmarks, lanzamientos).
2. **¿Cambió el requerimiento por algo del diseño interno?** — decisiones de
   implementación recientes (ADRs §4.6, refactors) que mutan supuestos previos:
   revalidar vecinas, no solo la tocada.
3. **¿Dónde duele mantener?** — crates repetidos, SLOs sin medición, tests
   lentos/flaky: señal de que toca spec de deuda antes de seguir.

**Gatillos de ejecución adelantada** (la cadencia fija es el mínimo, no el techo):
técnica de frontera citable nueva; cambio de ADR (§4.6); subida de dolor técnico
(SLO sin medir, test lento, crate duplicado).

**Salida del ciclo** (dirigida, evidencia > afirmación, máximo ~1 h de trabajo):
1. Veredicto por tema revisitado — `mantener | experimentar | adoptar | descartar` —
   con la tabla §3 actualizada (fuente y fecha).
2. Acciones encaminadas a spec SDD: gaps de frontera (p. ej. híbrido con rerank,
   caché semántico, cuantización data-oblivious) o deuda detectada.
3. ADR nuevo si el veredicto cambia una decisión (§4.6).
4. Cierre de SLO sin medición (§7.4) con job/test real.
5. Registro en CHANGELOG (`### Retrospectiva` en `Unreleased`).

**Reglas:** no bloquea features en curso (se programa entre lotes); si el ciclo
detecta desviación grave de SSOT (docs ≠ código), el fix es P0 y se ejecuta
antes de reanudar el lote.

---

## 3. Investigación de frontera (RSF/FRS) — evidencia

> Esta tabla se **revalida en cada retrospectiva de frontera** (§2.6, cadencia
> mínima: cada 3 refactors): las filas llevan veredicto y fecha de revisión.

| Tema | Hallazgo clave 2026 | Fuente | Decisión que motiva |
|---|---|---|---|
| SDD agéntico | El SDLC se reestructura: la disciplina se **relocaliza upstream** (specs precisas + gates + provenance); Fidelity/SER/TCI_agentic como gobernanza | SDAD, arXiv:2608.20341 | Adoptar §2 |
| TDD adversarial | Agente de tests vs agente de mutantes con feedback bidireccional: +8.56 % fault-detection, +63 % vs EvoSuite | AdverTest, arXiv:2602.08146 | Adoptar §2.4 y §5 |
| Test-gen guiada por mutación | Inyectar diffs de mutantes vivos en el prompt maximiza mutation score | MutGen, arXiv:2506.02954 | Realimentar survivors |
| Filtrado vectorial (FVS) | Ninguna estrategia (pre/post/in) domina; iFVS elige por selectividad y gana en QPS-recall | iFVS, arXiv:2607.22922 | FVS híbrida §4.4 |
| HNSW + PCA | Reducir dimensionalidad con PCA acelera la búsqueda antes del cómputo exacto | pHNSW, ASP-DAC'26 | Refinamiento opcional |
| Query engine | DataFusion es el motor SQL extensible en Rust con Arrow nativo; usado por Lance, InfluxDB, etc. | datafusion.apache.org | ADR-001 → **RQL propio** (ADR-013); DataFusion solo spike opcional |
| Columnar multimodal | Lance: append de columnas sin reescribir, zero-copy, blobs grandes, versionado | lancedb.com | ADR-002 → **descartado**: formato propio PagedFile + heap slotted (ADR-014) |
| Multi-modelo + SurrealQL | Grafos y vectores como records en un solo motor; `->edge->` y `embedding <|k|>` en una query | surrealdb.com | ADR-007 |
| WAL en Rust | WAL user-space a ~IOPS del dispositivo; CRC32C + torn-write recovery + group commit | arXiv:2507.13062 | ADR-006, §4.2 |
| Mutación Rust | `cargo-mutants` v27.1.0 (sharding, `--in-place`, `--in-diff`) | mutants.rs | CI §5 |
| PBT Rust | `proptest` 1.11 (estrategias explícitas + shrinking) | docs.rs/proptest | §5 |
| Embeddings multimodales | CLIP (img/texto), Whisper (audio→texto), MiniLM/e5 (texto); preferir `safetensors` | HF / Oracle 26 | ADR-005 → **ADR-016**: embeddings locales propios sin Candle/ONNX |
| File locking embebido (2026-10-12) | `std::fs::File::try_lock` estabilizado en Rust 1.89 (flock POSIX / LockFileEx Windows); redb 4.0 usa locks byte-range con `DatabaseAlreadyOpen`; `fs2` muerto desde 2018 → alternativa `fs4` | doc.rust-lang.org/1.89 · redb.rs · crates.io/crates/fs4 | **SPEC-0076**: lock exclusivo en sidecar `<data>.lock` + error `DatabaseInUse` |
| Compatibilidad de API (2026-10-12) | `#[non_exhaustive]` + sealed traits + `cargo-semver-checks` v0.51 (Action @v2, exit 100 = rojo); C-ABI versionado tipo `sqlite3_libversion()` | api-guidelines · cargo-semver-checks | **SPEC-0078**: congelar API + semver CI |
| Migración de esquema (2026-10-12) | SQLite `user_version` forward-only («old application should refuse to run»); redb `Database::upgrade()`; separar error «versión futura» de «fichero corrupto» | sqlite.org/pragma · redb design.md | **SPEC-0077**: `SchemaVersionTooNew` + `migrate_plan()` dry-run |
| Observabilidad embebida (2026-10-12) | `tracing` ~1.21 ns/evento sin subscriber; `metrics`+Prometheus tras feature OFF; `tracelet` OTLP 314 ns/span (3.7× más rápido que OTel) | tracing · metrics-rs · tracelet | **SPEC-0080**: spans + métricas con overhead cero por defecto |
| Group commit (2026-10-12) | Teoría 2026: política *greedy-pipelined* (flush en cuanto el device queda libre) a ~0.1 % del óptimo → `commit_delay ≈ 0`; SQLite `synchronous=NORMAL` = fsync en checkpoint | arXiv:2606.18187 · sqlite.org/wal | **SPEC-0081**: `FsyncPolicy{Full,Normal}` + batch ack |
| Gates SLO estadísticos (2026-10-12) | Mann-Whitney p<0.002 + CI 99 % (ASV); bootstrap pareado 10k con MDE declarado (ASE'26); CV ≈ 2.66 % en runners de GitHub → no gatear ratios fijos | asv · codspeed · ASE'26 | **SPEC-0082**: gates estadísticos en nightly |
| Cobertura por crate (2026-10-12) | `cargo-llvm-cov` 0.9.1 (`--fail-under-lines`, merge por condiciones); gate agregado + reporte per-crate, umbral duro solo en core/txn/wal | crates.io/cargo-llvm-cov | **SPEC-0079**: política de cobertura |
| Embeddings estáticos (2026-10-12) | Model2Vec destila sentence-transformers a embeddings estáticos; `model2vec-rs` pure-Rust + safetensors + WASM + `local-only` (potion-base-8M, 7.5 M params) | arXiv:2410.22517 · model2vec-rs | **SPEC-0083**: enmienda de ADR-016 (pesos estáticos sí, runtimes nativos no) |

---

## 4. Arquitectura

### 4.1 Vista C4 — Nivel 1 (Contexto)

```mermaid
C4Context
    title C4 Nivel 1 — RuscaDB en contexto
    Person(dev, "Desarrollador", "Incrusta RuscaDB en su app")
    System(ruscadb, "RuscaDB", "DB embebida multi-modelo + multimodal. Core Rust.")
    System_Ext(host, "App anfitriona", "Python / Node / Rust / C")
    System_Ext(emb, "Modelos de embedding", "CLIP (img/texto), Whisper (audio), e5/MiniLM (texto)")
    System_Ext(fs, "Filesystem / Object store", "Segmentos Lance, WAL, manifiestos")
    System_Ext(src, "Fuentes de ingesta", "Ficheros, streams, feeds")
    Rel(dev, host, "Programa con el SDK")
    Rel(host, ruscadb, "INSERT / QUERY / TRAVERSE / SEARCH", "FFI in-process")
    Rel(src, host, "Alimenta datos crudos")
    Rel(ruscadb, fs, "Lee/escribe segmentos + WAL", "I/O")
    Rel(ruscadb, emb, "Inferencia local", "in-process")
```

**Frontera:** RuscaDB posee almacenamiento, indexación, planificación y
transacción. **No** posee entrenamiento, red ni servidor. La inferencia es una
dependencia **opcional** (feature `ai`).

### 4.2 Vista C4 — Nivel 2 (Contenedores)

```mermaid
C4Container
    title C4 Nivel 2 — Contenedores internos
    Container_Boundary(core, "ruscadb-core — Dominio (hexágono)") {
        Component(record, "Record & Schema", "Rust puro", "Modelo unificado, catálogo")
        Component(ports, "Ports (traits)", "Rust puro", "StoragePort, IndexPort, EmbedPort, TxnPort, QueryPort")
    }
    Container(bind, "Binding layer", "PyO3/napi-rs/wasm/C-FFI", "Adapta la API al host")
    Container(facade, "ruscadb (fachada)", "Rust", "Composition root / DI")
    Container(query, "Query engine", "RQL propio", "SQL + grafo/vector/TS (datafusion opcional, ADR-013)")
    Container(storage, "Storage engine", "PagedFile / heap", "Páginas fijas + slots + blobs CAS (ADR-014)")
    Container(index, "Index layer", "HNSW + B-Tree/LSM", "ANN, secundarios, FTS, grafo")
    Container(wal, "WAL / Txn manager", "Rust", "Atomicidad multi-capa, MVCC")
    Container(ai, "Ingestion / AI hooks", "ruscadb-ai", "Embeddings locales propios (ADR-016)")
    Rel(bind, facade, "in-process")
    Rel(facade, query, "SQL / IR")
    Rel(facade, storage, "Read/Write")
    Rel(facade, wal, "Begin/Commit/Recover")
    Rel(query, storage, "Scan Arrow")
    Rel(query, index, "Lookup")
    Rel(ai, storage, "Escribe embeddings + blobs")
```

### 4.3 Workspace Cargo y dependencias (hexagonal)

```mermaid
graph TD
    core[ruscadb-core]
    storage[ruscadb-storage] --> core
    query[ruscadb-query] --> core
    vector[ruscadb-vector] --> core
    graph[ruscadb-graph] --> core
    multi[ruscadb-multimodal] --> core
    ai[ruscadb-ai] --> core
    wal[ruscadb-wal] --> core
    ffi[ruscadb-ffi] --> core
    py[ruscadb-py] --> ffi
    node[ruscadb-node] --> ffi
    facade[ruscadb fachada] --> storage & query & vector & graph & multi & ai & wal & core
    testkit[ruscadb-testkit] --> core
```

**Regla de oro:** las flechas apuntan **siempre hacia `ruscadb-core`**. El core
**no** conoce `lance`, `datafusion`, `candle` ni PyO3.

```
ruscadb/
├── Cargo.toml                 # [workspace] resolver = "2"
├── crates/
│   ├── ruscadb-core/          # dominio, ports, Record, catálogo, IR
│   ├── ruscadb-storage/       # PagedFile + buffer pool LRU-K (StoragePort)
│   ├── ruscadb-wal/           # WAL + recovery (TxnPort)
│   ├── ruscadb-txn/           # MVCC snapshot isolation + manifiesto
│   ├── ruscadb-query/         # RQL: lexer/parser/IR (QueryPort)
│   ├── ruscadb-vector/        # HNSW/IVF (IndexPort)
│   ├── ruscadb-fvs/           # filtrado vectorial híbrido (pre/in/post, iFVS)
│   ├── ruscadb-graph/         # CSR + traversal
│   ├── ruscadb-fts/           # índice invertido + BM25
│   ├── ruscadb-btree/         # B+tree (índice primario, ADR-015)
│   ├── ruscadb-ts/            # time-series (bucketing, ventanas)
│   ├── ruscadb-multimodal/    # blob store CAS
│   ├── ruscadb-ai/            # embeddings locales propios (ADR-016)
│   ├── ruscadb-crypto/        # XChaCha20-Poly1305 + Argon2id
│   ├── ruscadb-ffi/           # C ABI estable
│   ├── ruscadb-py/            # ctypes
│   ├── ruscadb-node/          # koffi
│   ├── ruscadb-wasm/          # WebAssembly
│   ├── ruscadb/               # fachada (composition root)
│   ├── ruscadb-testkit/       # PBT, oráculos, mutantes, fixtures
│   └── xtask/                 # cargo xtask trace / contract / judge
└── specs/                     # specs SDD machine-readable (pre-código)
```

### 4.4 Modelo de datos unificado — el `Record`

Un **solo** `Record` físico; cada modelo es una **proyección** sobre los mismos
campos.

```rust
/// Registro universal de RuscaDB: un solo tipo físico para los 5 modelos.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// Identidad estable (ULID): string ordenable por tiempo.
    pub id: RecordId,
    /// Escalares tipados: PK, columnas relacionales, timestamp (time-series).
    pub scalars: ScalarMap,
    /// Documento: payload JSON anidado y libre (modelo documental).
    pub doc: Option<JsonValue>,
    /// Grafo: aristas entrantes/salientes (modelo de grafo).
    pub edges: EdgeSet,
    /// Vector de embeddings: float32[d] (modelo vectorial).
    pub vector: Option<Embedding>,
    /// Blob multimodal: puntero a bytes (modelo multimodal).
    pub blob: Option<BlobPointer>,
    /// Versión MVCC + procedencia del embedding.
    pub meta: RecordMeta,
}
```

| Modelo | Proyección del Record | Índice que la sirve |
|---|---|---|
| Relacional | `scalars` + `id` como PK | B+tree / primary |
| Documentos | `doc` (JSON anidado) | índice secundario sobre path |
| Grafos | `edges` (`in`/`out`) + `id` nodo | aristas + traversal CSR |
| Vectores | `vector: float32[d]` | HNSW (ANN) |
| Time-series | `scalars["ts"]` append-only | partición temporal en Lance |
| Multimodal | `blob` (pointer) + `vector` | blob store CAS + HNSW |

Una tabla = conjunto de `Record` persistidos en **páginas fijas con heap
slotted** (buffer pool LRU-K): `scalars` como mapa tipado, `doc` como payload
JSON, `edges` como lista de aristas, `vector` como `FixedSizeList<Float32,d>`,
`blob` como puntero al blob store CAS. **Un storage, cinco índices.**
`RecordMeta.embedding_version` habilita versionado (ADR-009).

### 4.5 Flujo de un INSERT multimodal

```mermaid
sequenceDiagram
    autonumber
    participant App as App anfitriona
    participant Txn as WAL / Txn
    participant AI as AI hooks (CLIP)
    participant SE as Storage (Lance)
    participant IDX as Index (HNSW/B-Tree)
    App->>Txn: begin()
    Txn-->>App: txn_id
    App->>SE: append_blob(path) -> BlobPointer
    App->>AI: embed(image, prompt)
    AI-->>App: vector float32[512]
    App->>Txn: stage(Record)
    Txn->>Txn: write WAL entry (CRC32C)
    App->>SE: append(Record)  %% columnar, sin reescribir
    App->>IDX: index(vector, id) + index(scalars)
    App->>Txn: commit()  %% F1 PREPARE -> F2 fsync -> F3 PUBLISH
    Txn-->>App: CommitResult{lsn, version}
```

**Invariante:** el `Record` es visible solo tras `commit`, cuando (1) el WAL
está fsync, (2) el segmento Lance está escrito, y (3) el **manifiesto** (MVCC)
apunta a la nueva versión. Todo lo demás es recuperable por replay del WAL.

### 4.6 ADRs iniciales (veredicto único + tradeoff)

| ID | Decisión | Alternativas | Tradeoff |
|---|---|---|---|
| ADR-001 | **RQL propio** (parser + executor hand-written en `ruscadb-query`); DataFusion evaluado y descartado como base → spike opcional probado | DataFusion + dialecto; SQLite VDBE; DuckDB | +sin dependencia externa, dialecto KNN/TRAVERSE/TS libre; −reescribir planner; ver ADR-013 |
| ADR-002 | ~~Lance/Arrow~~ → **PagedFile + heap slotted propio** con buffer pool LRU-K (ADR-014) | Parquet puro; Arrow IPC; JSONL | +sin dependencia columnar, build reproducible; −sin cero-copy Arrow en frontera |
| ADR-003 | ~~redb~~ → **B+tree propio** (`ruscadb-btree`) + capa MVCC propia (ADR-015) | RocksDB (C++); sled; LMDB | +sin C++, repositorio autocontenido; −RocksDB más maduro en write-heavy |
| ADR-004 | **HNSW** primario; IVF+PQ fallback; FVS híbrida iFVS | IVF-PQ puro; DiskANN; brute-force | +recall/latencia; −RAM y borrado costoso (tombstones) |
| ADR-005 | ~~Candle/ONNX~~ → **embeddings locales propios** (`ruscadb-ai`, sin runtime de terceros) (ADR-016) | ONNX Runtime; libtorch; servicio remoto | +portabilidad WASM, 0 dependencias nativas pesadas; −menos kernels GPU que ONNX |
| ADR-006 | **WAL lógico global** + **MVCC** por manifiesto | WAL por índice; tx ligeras Lance; sin WAL | +recuperación consistente; −punto de serialización global (mitigado con group commit) |
| ADR-007 | Un lenguaje: SQL + extensiones (`->`, `@>`, `TRAVERSE`, `KNN`, `TS`) | DSL binaria; JSON query; SurrealQL completo | +una curva, tooling SQL; −versionar la sintaxis extendida |
| ADR-008 | **Zero-copy** en la frontera (Arrow C Data Interface) | marshalling por copia; JSON en frontera | +rendimiento/memoria; −contrato ABI de Arrow |
| ADR-009 | **Versionado de embeddings** (`model_id`+dim); índice por versión | reembedding destructivo; columna por modelo | +migración incremental; −espacio y varios índices |
| ADR-010 | Directorio auto-descriptivo (`manifest.json`+`data/`+`wal/`+`index/`+`blobs/`) | archivo único monolítico | +paralelismo/recovery por partes; −no es «un solo fichero» (empaquetado opcional) |
| ADR-011 | C-ABI estable (`ruscadb-ffi`) + drivers finos | reimplementar por lenguaje; gRPC | +un core; −herencia de límites del ABI C |
| ADR-012 | API síncrona + `rayon`; `tokio` solo para I/O interno | async-first; threads puros | +API simple para embebido; −menos orquestación async fina |
| ADR-013 | **Spike `TableProvider` opcional** de DataFusion (feature `datafusion`, OFF por defecto) que expone filas nativas al planner de DataFusion; el motor propio RQL se mantiene | reemplazar RQL completo por DataFusion; adaptador a mano sin DataFusion; no evaluar | +paridad SQL demostrada (AC-0060-02/04) costeando solo quien lo habilita: árbol 34→894 crates (+860), artefacto 779 KB→133 MiB, build frío ~340 s; −la CI `--all-features` compila el spike (~6 min la primera vez, amortizado por rust-cache) |
| ADR-014 | **Formato físico propio**: PagedFile (páginas fijas) + heap slotted + buffer pool LRU-K; blobs CAS (SHA-256) propios — ADR-002 desviado | Lance/Arrow; Parquet; JSONL | +sin dependencia columnar, layout controlado, WASM-friendly; -sin cero-copy Arrow nativo (FF-09 queda objetivo, no realidad) |
| ADR-015 | **B+tree propio** (`ruscadb-btree`) como índice primario + MVCC por manifiesto propio — ADR-003 desviado | redb; sled; LMDB | +autocontenido, sin C++; -menos maduro que redb/LMDB en write-heavy extremo |
| ADR-016 | **Embeddings locales propios** (`ruscadb-ai`, `safetensors`, sin Candle/ONNX) — ADR-005 desviado | Candle; ONNX Runtime; libtorch | +0 dependencias nativas, portabilidad WASM total; -menos kernels GPU; feature `onnx` vacía hasta runtime real. **Enmienda (SPEC-0083, 2026-10-13): pesos estáticos SÍ** — `model2vec-rs` 0.3 (`local-only` + `fancy-regex`, safetensors locales, jamás descarga) tras la feature `static-embeddings` (default OFF); **runtimes NO** (Candle/ONNX siguen excluidos) |

### 4.7 Fitness functions arquitectónicas (CI T1)

| ID | Regla | Verificación | Umbral | Sev |
|---|---|---|---|---|
| FF-01 | Sin ciclos entre crates | test sobre `cargo metadata` | 0 ciclos | 🔴 |
| FF-02 | Dominio sin infra (`core` no importa adapters) | grafo de imports | 0 aristas salientes | 🔴 |
| FF-03 | Puertos antes que adapters | contrato en `testkit` | 100 % ports implementados | 🔴 |
| FF-04 | `unsafe` acotado y justificado | `#![forbid(unsafe_code)]` en core; clippy | 0 unsafe en core; 100 % con `// SAFETY:` | 🔴 |
| FF-05 | Tamaño de módulo | `tokei` | ≤ 500 LOC (warn) / 800 (block) | 🟡 |
| FF-06 | Tamaño/complejidad de función | `cargo xtask check-complexity` (ratchet) | ≤ 60 LOC, complejidad ≤ 10; baseline solo baja | 🔴 |
| FF-07 | Tipos/docs en API pública | clippy `missing_docs` | 0 items sin doc/tipo | 🟡 |
| FF-08 | Mutation score | `cargo-mutants` | ≥ 70 % (merge) / ≥ 85 % (nightly) | 🔴 |
| FF-09 | Zero-copy en frontera | test de contrato | 0 copias en ruta caliente | 🟡 |
| FF-10 | Presupuesto de dependencias | `cargo-deny` | 0 HIGH/CRITICAL; 1 versión/crate | 🔴 |
| FF-11 | Contratos SDD presentes | `specs/*.md` | 100 % features con spec | 🟡 |
| FF-12 | Recovery obligatorio | crash-replay del WAL | 0 pérdidas; estado == pre-crash | 🔴 |

---

## 5. Storage Engine y gestión transaccional

### 5.1 Decisiones de frontera

| # | Decisión | Veredicto | Tradeoff |
|---|---|---|---|
| D1 | Formato | **Lance + Arrow (zero-copy)** | +append columnas, lectura selectiva de blobs; −ecosistema joven |
| D2 | Query engine | **DataFusion in-process** | +planner maduro; −compilación pesada |
| D3 | Metadatos/grafo/FTS | **redb (B-tree) + LSM** | +escritura secuencial; −read amplification |
| D4 | Vectorial | **HNSW + PQ/rabitQ opcional** | +recall; −RAM y build |
| D5 | FVS | **híbrido por selectividad + iFVS** | +QPS-recall; −complejidad de codebooks |
| D6 | Durabilidad | **WAL global + group commit** | +throughput (~29× @ c=64); −p50 sube al agrupar |
| D7 | Concurrencia | **MVCC snapshot isolation** | +lecturas sin lock; −GC/bloat |
| D8 | Memoria | **buffer pool LRU-K + budget duro** | +control de footprint; −misses si budget bajo |
| D9 | Compresión | **ZSTD por bloque + page 4 KiB** | +ratio 3–8×; −CPU en caliente |
| D10 | Blobs | **CAS por hash + refcount** | +dedup, fuera del buffer pool; −GC referencial |

### 5.2 Layout en disco

```
ruscadb.db/
├── MANIFEST.json          # entrypoint versionado (schema_version, epoch, punteros)
├── CATALOG/catalog.rdb    # map object_id -> descriptor + schema
├── WAL/wal.log            # append-only, frames CRC32C, tx_id LSN
├── DATA/<table>/          # segmentos Lance (*.lance + _versions/)
├── META/graph|fts|kv/     # CSR, inverted index BM25, LSM tiers
├── BLOBS/ab/cd/<sha>.blob # CAS sharding 2 niveles + refs/
├── SCHEMA/v0001..vN.json  # migraciones versionadas
└── LOCK                   # lock exclusivo (single-writer embebido)
```

El **manifiesto** es la fuente de verdad atómica (escritura `tmp+fsync+rename`).
Cada `schema_version` es una migración inmutable; `add column` es
metadata-only con backfill lazy.

### 5.3 Protocolo ACID multi-capa

```
BEGIN ──► tx_id = alloc()  (snapshot = checkpoint_lsn + in-flight set)
  ├─ 1. DML bufferizado en memtables privadas (no toca disco)
  ├─ 2. Blobs: write a CAS (idempotente por hash)
  ├─ 3. Vectores: append a staging Lance fragment (no visible)
  ├─ 4. Metadatos/grafo/FTS: delta privado
  └─ COMMIT (atómico):
       F1 PREPARE  → commit record en WAL: {tx_id, ops, blob_hashes, frag_ids, kv_deltas}
       F2 fsync(group) → durable (group commit)
       F3 PUBLISH  → aplica a estructuras visibles + bump MANIFEST.epoch (rename atómico)
       F4 ack
```

- **Atomicidad cross-capa:** el WAL escribe *punteros* (hash/frag_id), nunca el
  blob. F3 publica el nuevo `epoch` que referencia fragments y blobs; un commit
  a medias (< F3) no es visible.
- **WAL global único:** elimina el WAL interno de la LSM (sin 2PC entre WALs).
- **Durabilidad configurable:** `Always` / `GroupCommit` (default) / `OsBuffered`.

**Frame WAL:** `[ len u32 | lsn u64 | tx_id u64 | kind u8 | payload | crc32c u32 ]`.
Torn write = primer frame con CRC inválido → **truncar** al último válido (nunca
reparar). Recovery = replay idempotente desde `checkpoint_lsn`.

**MVCC:** cada versión `{created_tx, deleted_tx|NULL, lsn}`; visibilidad por
`tx_id`; write-write = first-committer-wins (SI, no serializable por defecto);
reaper por `low_watermark_tx`.

**Invariante SI-1:** todo commit ack'd (F4) es recuperable tras crash,
exactamente con sus blobs, vectores y metadatos; ningún commit no-ack'd es
visible.

### 5.4 Índices por modelo y FVS

| Modelo | Estructura | Parámetros | Tradeoff |
|---|---|---|---|
| Relacional | B+tree | page 4 KiB | orden/range; −write in-place |
| Documento | JSON path index | paths declarativos | `doc.tags[*]`; −no declarado = scan |
| Grafo | CSR + delta LSM | offsets u32/u64 | traversal cache-friendly; −compaction |
| Vector | HNSW (+PQ) | `M=32`, `efC=200`, `efS=64–256` | recall ~0.95–0.99; −RAM ∝ N·M·dim·4B |
| Full-text | inverted + BM25 | k1=1.2, b=0.75 | ranking híbrido; −postings grandes |
| Blob | CAS sha256 + refcount | sharding `ab/cd/` | dedup; −GC transaccional |

**FVS por selectividad `s`:** `s ≥ 0.6` → post-filtering; `0.05 ≤ s < 0.6` →
iFVS; `s < 0.05` → pre-filtering; refinamiento PCA (pHNSW) antes del cómputo
exacto.

### 5.5 Traits clave (firmas Rust + invariantes)

```rust
/// Punto de entrada del motor de almacenamiento.
/// # Invariantes
/// - I1: toda lectura fuera de transacción usa el último snapshot publicado.
/// - I2: `begin` nunca bloquea a lectores; writers serializados por TxnManager.
/// - I3: si `commit` devuelve Ok, el efecto es durable y visible (SI-1).
pub trait StorageEngine: Send + Sync {
    type Txn: TxnManager;
    /// Abre/crea la base, valida manifiesto y ejecuta recovery del WAL.
    /// Errors: [`RuscaError::CorruptManifest`], [`RuscaError::WalRecoveryFailed`].
    fn open(path: &std::path::Path, config: &EngineConfig) -> Result<Self, RuscaError>
    where Self: Sized;
    /// Inicia una transacción con aislamiento snapshot.
    fn begin(&self, isolation: Isolation) -> Result<Self::Txn, RuscaError>;
    /// Cierra limpio: checkpoint + truncado de WAL + release del lock.
    fn close(self) -> Result<(), RuscaError>;
}

/// Gestor transaccional multi-capa (orquesta blob/vector/metadatos).
/// # Invariantes
/// - I1: `commit` es atómico cross-capa (F1–F3); nunca expone estado parcial.
/// - I2: group commit coalesce fsyncs sin perder durabilidad.
/// - I3: un `tx_id` es único y monótono creciente; nunca se reutiliza.
pub trait TxnManager {
    /// Bufferea una mutación sin publicar. No toca disco.
    fn stage(&mut self, op: Mutation) -> Result<(), RuscaError>;
    /// Read-your-writes: lee del snapshot + delta privado.
    fn get(&self, key: &Key) -> Result<Option<Value>, RuscaError>;
    /// Commit en 2 fases (PREPARE → PUBLISH) con WAL global.
    fn commit(self) -> Result<TxId, RuscaError>;
    /// Aborta y libera recursos (blobs staging sin ref, fragments no publicados).
    fn rollback(self) -> Result<(), RuscaError>;
}

/// Índice vectorial ANN (HNSW + cuantización opcional).
/// # Invariantes
/// - I1: `search` solo devuelve candidatos visibles para el snapshot.
/// - I2: la metadata (`model_id`,`dim`,`metric`) debe coincidir con la query.
/// - I3: `insert` es idempotente por `VectorId`; reinsertar actualiza la versión.
pub trait VectorIndex: Send + Sync {
    type Id: Copy + Eq + std::hash::Hash;
    fn build(params: &HnswParams, metric: Metric) -> Result<Self, RuscaError>
    where Self: Sized;
    fn search(&self, query: &[f32], k: usize, ef_search: usize, filter: Option<&Filter>)
        -> Result<Vec<(Self::Id, f32)>, RuscaError>;
    fn insert(&self, id: Self::Id, vector: &[f32], meta: EmbeddingMeta) -> Result<(), RuscaError>;
}

/// Almacén de grafo (adyacencia CSR + traversal).
/// # Invariantes
/// - I1: las aristas respetan el snapshot MVCC (sin aristas huérfanas).
/// - I2: un traversal tiene profundidad/límite superior (protección de RAM).
pub trait GraphStore: Send + Sync {
    fn neighbors(&self, node: NodeId, snapshot_lsn: Lsn) -> Result<Vec<Edge>, RuscaError>;
    fn traverse(&self, start: NodeId, dir: Direction, max_depth: u16, max_nodes: usize)
        -> Result<Vec<NodeId>, RuscaError>;
}

/// Blob store content-addressed para multimodal.
/// # Invariantes
/// - I1: `put` es idempotente (mismo contenido ⇒ mismo hash, dedup).
/// - I2: todo blob referenciado por un commit durable tiene `refcount >= 1`.
/// - I3: los blobs grandes NO entran al buffer pool (streaming directo).
pub trait BlobStore: Send + Sync {
    fn put(&self, bytes: &[u8]) -> Result<BlobHash, RuscaError>;
    fn get_range(&self, hash: &BlobHash, range: Range<u64>) -> Result<Vec<u8>, RuscaError>;
    fn unref(&self, hash: &BlobHash, tx_id: TxId) -> Result<(), RuscaError>;
}

/// Write-Ahead Log global: durabilidad y recovery.
/// # Invariantes
/// - I1: el WAL se escribe (CRC32C) y fsync'ea ANTES de publicar el manifiesto.
/// - I2: `replay` desde `checkpoint_lsn` es idempotente y determinista.
/// - I3: una cola rasgada se trunca al último frame CRC-válido (nunca se repara).
pub trait Wal: Send + Sync {
    fn append(&self, tx_id: TxId, record: &CommitRecord) -> Result<Lsn, RuscaError>;
    fn sync_group(&self, through: Lsn) -> Result<(), RuscaError>;
    fn recover(&self, checkpoint_lsn: Lsn) -> Result<Lsn, RuscaError>;
}
```

### 5.6 Memoria, compresión y escalado

- **Buffer pool** 4 KiB, **LRU-K (K=2)** (o LFU con aging para scan-heavy);
  **presupuesto RAM duro** `memory_budget_bytes` (default `min(25 % RAM, 2 GiB)`).
- **Zero-copy** Arrow/Lance sobre mmap; `MADV_SEQUENTIAL` en scans,
  `MADV_RANDOM` en lookups.
- **Vectores:** grafo HNSW en RAM; si `N·M·4B` excede el budget → PQ/rabitQ o
  IVF en disco. **Blobs:** streaming directo, 0 participación en el pool.
- **ZSTD por bloque** (nivel 3 caliente / 9 frío); page 4 KiB; bloques Lance
  64–256 KiB. **Backpressure** vía group-commit batch (no OOM).

| Escala | Estrategia dominante |
|---|---|
| MB | todo en RAM, 1 segmento, cero compaction |
| GB | LSM activo, LRU-K, HNSW en RAM, compaction tiered |
| 100 GB | mmap columnar, HNSW+PQ, GC MVCC, checkpoint |
| TB | sharding por tabla, IVF-en-disco, blobs fuera, leveled compaction |

**Benchmarks objetivo (metas, no promesas):** point read p50/p95/p99 (GB:
50 µs / 300 µs / 1.5 ms), recall@10 ≥ 0.97, write QPS c=64 ≥ 8k (GB), blob
ingest ≥ 500 MB/s, overhead ≤ 1.5×. Baseline honesto: medir `fdatasync` del
host primero (p. ej. ~878 µs ⇒ techo ≈ 1.140 writes/s sin group commit).

---

## 6. Seguridad y hardening

> DB **in-process**: sin frontera de proceso. Un fallo de memoria en FFI, parser,
> HNSW o deserialización es un fallo de la **app anfitriona** (RCE/corrupción).

### 6.1 Veredicto

**RuscaDB es aprobable para MVP embebido solo si estos controles son
release-blocking.** «Seguro por estar en Rust» es falso: `unsafe` (FFI, HNSW,
mmap), deserialización Arrow/ONNX y el parser son la superficie real.

### 6.2 Modelo de amenazas STRIDE

| Componente | Amenaza | Ejemplo | Mitigación |
|---|---|---|---|
| Query parser | Inyección | interpolar input en WHERE | AST tipado + queries parametrizadas + allowlist de identificadores |
| Query parser | DoS | `OR` anidado, regex catastrófica | complexity budget, regex lineal `size_limit`, límites de profundidad/timeout |
| Query parser | Elevación | `file()`, `http::get()` | capabilities `file/net/script/embed` **off por defecto** |
| Blob/Arrow deser | RCE | Parquet/IPC malformado | validar lengths/offsets, no mmap de archivos no confiables, fuzz continuo |
| HNSW (unsafe) | OOB | lista de vecinos corrupta | invariantes `debug_assert`, no `get_unchecked` sin SAFETY, miri+fuzz |
| WAL | Torn write/tampering | crash mid-frame, edición | CRC32C por frame, fsync atómico, truncar/rechazar |
| FFI | UAF/UB | `len` incorrecto, doble free | `#[repr(C)]`, validar `(ptr,len)`, `catch_unwind`, handle table con generación |
| Supply chain | tampering | crate/`build.rs` malicioso | cargo-audit + deny + vet, lockfile, registries allowlist |
| Modelos | RCE/integrity | `.onnx` malicioso | preferir `safetensors`, op-set restringido, hash+firma, shapes límite |

### 6.3 Política de `unsafe`

```toml
[lints.rust]
unsafe_op_in_unsafe_fn = "deny"
unsafe_code            = "deny"   # solo crates designados lo habilitan
[lints.clippy]
undocumented_unsafe_blocks    = "deny"
missing_safety_doc            = "deny"
multiple_unsafe_ops_per_block = "deny"
```

Cada bloque `unsafe` lleva `// SAFETY:`; allowlist versionada
(`unsafe-allowlist.toml`) con conteo por crate; `cargo-geiger`, `miri`,
ASan/UBSan en CI. Ningún `unsafe` nuevo sin SAFETY + test/fuzz + revisión de un
segundo ingeniero.

### 6.4 Límites de recursos (defaults seguros)

| Recurso | Límite default | Enforcement |
|---|---|---|
| Profundidad AST / recursión | 64 | guard clause + trampoline |
| Query complexity budget | 100 000 unidades | planner rechaza antes de ejecutar |
| Timeout de query | 5 000 ms | deadline cooperativo + cancel token |
| `LIMIT` implícito | 1 000 filas | planner inyecta si falta |
| Blob | 256 MiB; cuota total | rechazo temprano |
| Traversal grafo | depth 16 / fan-out 10 000 | corte + error |
| Dimensión vector | ≤ 4 096 | validación en INSERT/build |
| Memoria del proceso | budget vía `GlobalAlloc` cap | rechazo `ResourceLimit` |
| Regex | `size_limit` 1 MiB | crate `regex` lineal |

Path safety: `file()` solo dentro de *sandbox root* (canonicalizar + prefijo;
anti `..`/symlink). Anti-amplificación: ZSTD con límite de ratio (anti zip-bomb).

### 6.5 Datos en reposo y supply chain

- **Cifrado opcional** AEAD XChaCha20-Poly1305 / AES-256-GCM; passphrase →
  Argon2id → DEK; KEK en OS keychain; `secrecy`+`zeroize`.
- **Integridad:** CRC32C (WAL) + BLAKE3 (páginas/manifiesto).
- **Supply chain:** `Cargo.lock --locked`, `cargo-audit`, `cargo-deny`
  (advisories/licenses/bans/sources), `cargo-vet`, toolchain pinneada, SBOM
  CycloneDX por release, `gitleaks` pre-commit.
- **Checklist OWASP** mapeado (A01–A10) y gates pre-commit (§2.1).

**Exit criteria de seguridad (bloqueantes):** T1+T2 verdes; fuzz sin crash 7
días; SBOM + `cargo vet --locked` limpios; 0 `unsafe` sin SAFETY.

---

## 7. Estrategia de verificación y calidad

### 7.1 Gates T1/T2/T3

**T1 — determinista (<90 s, bloquea merge):** `cargo fmt --check`, `clippy -D
warnings`, `nextest` (unit + fast integration), doctests, `xtask trace`, unsafe
audit (`geiger` ≤ 2/1k LOC), `cargo deny && cargo audit`, `insta --check`.

**T2 — LLM-judge (<10 min, bloquea merge):** Spec Fidelity ≥ 0.90, behavioural
spec (pre/post), adversarial review (0 HIGH abiertos), mutantes in-diff
(`cargo mutants --in-diff` MS ≥ 70 %), judge `repeat:3 temp=0` majority ≥ 2/3.

**T3 — regression nightly (<60 min, alert-only):** mutation full MS ≥ 85 %
(32 shards), PBT 10 000 casos, crash recovery 10k fault points, differential
parity ≥ 99.9 %, fuzzing 3600 s, loom, miri, criterion P95 ≤ +5 %,
cross-platform (Win/Linux/macOS × stable/MSRV).

```
MERGE  ⇔  T1 verde ∧ T2 verde ∧ spec trazada ∧ 0 survivors reales en diff
          ∧ MS_diff ≥ 70% ∧ unsafe justificado
T3 falla ⇒ issue blocking (+ rollback si toca durabilidad)
CFR > 5% o corrupción escapada ⇒ congelar merges + postmortem blameless
```

### 7.2 Matriz de tests por capa

| Capa | Qué valida | Herramienta |
|---|---|---|
| Unit | contratos de módulo, BVA | `nextest` |
| Property-based | invariantes storage/query | `proptest 1.11` |
| Integration ACID | commit/rollback, aislamiento, WAL | `nextest` + `fail` |
| Crash recovery | SIGKILL en cualquier punto, reabrir | fault points + proceso hijo |
| Differential | RuscaDB vs SQLite/DataFusion/DuckDB | `rusqlite`/`datafusion`/`duckdb` |
| Fuzzing | parser, WAL/CRC, blob, FFI, modelos | `cargo-fuzz` |
| Concurrency | WAL writer/reader, buffer pool | `loom` |
| UB/unsafe | layout, FFI, codecs, zero-copy | `miri` nightly |
| Snapshot | planes, ASTs, errores | `insta` |
| Benchmarks | throughput/latencia | `criterion` + `critcmp` |
| Recall vectorial | recall@k vs ground-truth | brute-force kNN |

**BVA por variable:** `min-1, min, min+1, max-1, max, max+1, 0, "", None, NaN,
overflow` sobre `page_id`, `lsn`, `dim`, `k`, `txn_id`, `blob_len`, `checksum`.
**Pairwise t=2** sobre `page_size × wal_sync × cache_policy × isolation`; subir a
**t=4** donde persistan supervivientes.

### 7.3 Invariantes verificables (PBT)

| # | Invariante | Propiedad | Template |
|---|---|---|---|
| I1 | Durabilidad tras crash | `commit ∧ crash ⇒ reopen ⇒ presente` | boundary + crash injection |
| I2 | Atomicidad COMMIT multi-capa | todo-o-nada entre capas | idempotent/atomic |
| I3 | Idempotencia de replay WAL | `replay(replay(w)) == replay(w)` | idempotent |
| I4 | Consistencia índice↔datos | `lookup(index,k) ⊆ scan(data)` ∧ viceversa | roundtrip |
| I5 | Recall HNSW ≥ objetivo | `recall@k(hnsw, exact) ≥ R` | metamorphic + estadístico |
| I6 | Roundtrip encode/decode blobs | `decode(encode(b)) == b` | roundtrip |
| I7 | Snapshot isolation sin dirty reads | `read(t2) ∌ write(t1)` hasta commit | isolation |
| I8 | Metamorphic de filtros | `f(x+k)==f(x)+k`; `reverse(reverse(x))==x` | metamorphic |
| I9 | Purity del planner | `plan(q)` determinista, 0 I/O | pure |
| I10 | CRC detecta corrupción | `flip_bit ⇒ Err` tipado, nunca panic/UB | boundary |

Invariante inválido ⇒ **se descarta** (Best-of-N), no se repara.

### 7.4 SLO de calidad

| SLO | Merge | Nightly |
|---|---|---|
| Line / branch coverage (core) | ≥ 80 % / ≥ 70 % | ≥ 90 % / ≥ 80 % |
| **Mutation score** | **≥ 70 %** | **≥ 85 %** |
| Flakiness rate | < 1 % | < 0.5 % |
| Differential parity | — | ≥ 99.9 % |
| Latencia P95 | ≤ +5 % | ≤ +5 % |
| HNSW recall@10 | — | ≥ 0.95 |
| Crash recovery pérdida | — | **0 registros** |
| CFR / MTTR corrupción | < 5 % | < 24 h |
| Unsafe budget | ≤ 2/1k LOC | ↓ |

### 7.5 Matriz de trazabilidad (extracto)

| Req | Spec/AC | Test | Cov (l/b) | MS | Gate |
|---|---|---|---|---|---|
| FR-0002-01 | AC-0002-01 | `test_ac_0002_01_wal_durability_after_restart` | 92/78 | 83 % | T1+T2 ✅ |
| FR-0056-02 | AC-0056-02 | `test_ac_0056_02_kill_after_fsync_durable` | 92/78 | 83 % | T1+T2 ✅ |
| FR-0002-02 | AC-0002-02 | `test_ac_0002_02_wal_recovery_truncated_tail` | 88/74 | 74 % | T2 ✅ |
| FR-0034-01 | AC-0034-01 | `test_ac_0034_01_recall_at_10_meets_target` | 90/70 | 71 % | T2 ✅ |
| (sin mapear) | — | — | — | — | **T1 ❌** |

> Nota (retrospectiva 2026-10-12): revisión de la SSOT — las filas citan los
> tests **reales** (`test_ac_0002_*`, `test_ac_0056_02`, `test_ac_0034_01`;
> vigilar `cargo xtask trace`). Cov/MS son cifras de referencia por
> componente; la medición viva la hacen `coverage_gate.py` y
> `mutation_diff_gate.py` en CI (SLOs §7.4).

---

## 8. Hoja de ruta por fases

| Fase | Objetivo | Entregables clave | Exit criteria |
|---|---|---|---|
| **F0 — Fundación** (sem 1–2) | Esqueleto y metodología | workspace Cargo, `specs/` template, `xtask trace`, CI T1, lints unsafe, `deny.toml`, `cargo-mutants` | T1 < 90 s; 100 % trazado; FF-01/02/04 verdes |
| **F1 — Storage/WAL** (mes 1–2) | Núcleo durable | `ruscadb-core` + `ruscadb-storage` + `ruscadb-wal`; manifiesto, WAL CRC32C, MVCC, buffer pool | I1–I4/I10; crash recovery 0 pérdida; MS ≥ 70 % |
| **F2 — Query engine** (mes 3) | Lenguaje de consulta | `ruscadb-query` con DataFusion + dialecto (`->`, `@>`, `TRAVERSE`, `KNN`), planner, EXPLAIN | differential vs SQLite/DataFusion ≥ 99.9 %; fuzz parser 0 crash |
| **F3 — Índices y grafos** (mes 3–4) | Acceso rápido | `ruscadb-vector` (HNSW+iFVS), `ruscadb-graph` (CSR), FTS BM25 | recall@10 ≥ 0.95; I4/I9; loom verde |
| **F4 — Multimodal/IA** (mes 4–5) | Ingesta vectorizada | `ruscadb-multimodal` + `ruscadb-ai` (Candle/ONNX), versionado de embeddings | I6 roundtrip 1.0; 0 UB en FFI; modelo no allowlisted ⇒ rechazo |
| **F5 — Bindings** (mes 5) | Interoperabilidad | `ruscadb-ffi` (handle table), `ruscadb-py`, `ruscadb-node`, WASM | 0 UB ASan/UBSan en suite FFI; SDK Python/Node funcional |
| **F6 — Hardening/Release** (mes 6) | Producción embebida | cifrado en reposo, SBOM, cross-platform, AdverTest continuo | MS ≥ 85 %; SLO §7.4 en verde sostenido; exit criteria §6.5 |
| **F7 — Producción** (olas 0–4) | De MVP a estado del arte | lock cross-proceso, migración forward-only, API stability + semver CI, observabilidad, group commit, coverage por crate, gates SLO, reclusión de storage, catálogo ampliado, docs de operación, examples, hardening P2, embeddings estáticos | auditoría readiness 10/10 criterios LISTO; T1 verde sostenido; 0 riesgos abiertos de datos |

Cada fase se ejecuta **spec-first**: se escriben `specs/<feature>.md` + tests
RED antes de tocar código; el gate de fase es la matriz de trazabilidad
actualizada.

### 8.1 Plan de producción 2026 (Olas 0–7)

> Origen: auditoría *production readiness* (2026-10-12) con veredicto
> «**NO apto para producción**» (10 criterios: API ❌, IA real ❌, resto ⚠️) y
> research de frontera correspondiente (§3, filas 2026-10-12). Cada spec se
> escribe con `status: planned` y se implementa al entrar su ola; al cerrar,
> se pone `implemented` con sus AC trazados.

| Spec | Feature | Ola | Objetivo | Frontera 2026 |
|---|---|:---:|---|---|
| SPEC-0076 | `cross_process_lock` | 0 | Lock exclusivo no-bloqueante en sidecar `<data>.lock` + error `DatabaseInUse` + test multi-proceso real | std `File::try_lock` (Rust ≥1.89) |
| SPEC-0077 | `schema_migration` | 0 | Migración forward-only: `SchemaVersionTooNew` (≠ `CorruptManifest`), runner atómico y `migrate_plan()` dry-run | SQLite `user_version` / redb `upgrade()` |
| SPEC-0078 | `api_stability` | 1 | `#[non_exhaustive]` en enums públicos, política `#[deprecated]`, `cargo-semver-checks` en CI, `ruscadb_version()` + `RUSCADB_ABI_VERSION` en FFI | API guidelines + semver-checks v0.51 |
| SPEC-0079 | `coverage_policy` | 1 | Gate de cobertura workspace ≥80 % + reporte per-crate + umbral duro en core/txn/wal | cargo-llvm-cov 0.9 |
| SPEC-0084 | `ops_docs` | 1 | Docs de operación (backup/restore/upgrade) + `SECURITY.md` alineado con el código real | — |
| SPEC-0080 | `observability` | 2 | Spans `tracing` (commit/checkpoint/page_fault/lock_wait) + `metrics` tras feature OFF (histograma de latencia, hit-rate) | tracing ~1.2 ns · metrics |
| SPEC-0081 | `group_commit` | 2 | Writer thread + batching *greedy* + `FsyncPolicy{Full,Normal}`; crash-harness «kill durante batch» | arXiv:2606.18187 |
| SPEC-0085 | `storage_reclamation` | 2 | Free-list de páginas del heap + GC de grafo/FTS | deuda §MVP |
| SPEC-0086 | `catalog_scale` | 2 | Catálogo sin techo de 64 KiB / 16 páginas | — |
| SPEC-0082 | `slo_gates` | 3 | Gates estadísticos: Mann-Whitney para latencia, bootstrap pareado para recall@10, A/A de noise floor | ASV / ASE'26 |
| SPEC-0087 | `examples` | 4 | `examples/` ejecutables + guía de API para terceros | — |
| SPEC-0088 | `p2_hardening` | 4 | Auth de sesión en MCP + rotación de claves (KMS-lite) | — |
| SPEC-0083 | `static_embeddings` | 4 | Feature `static-embeddings` con `model2vec-rs` (potion-base-8M, `local-only`); enmienda de ADR-016 | arXiv:2410.22517 |
| SPEC-0089 | `release_automation` | 5 | Automatización de releases/tags + validación CHANGELOG/commits (job `commits` en PR, `release.yml` con SBOM) | release-please / git-cliff |
| SPEC-0090 | `msrv_gate` | 5 | Job `msrv` en CI con el piso `rust-version` (1.89) y `cargo check` | cargo `rust-version` |
| SPEC-0091 | `mcp_advanced_write` | 6 | `Database::update` estructurado + tools MCP `update`/`delete` (sin SQL en el adapter, RBAC delegado) | escritura MCP estructurada 2026 |
| SPEC-0092 | `branch_coverage_report` | 6 | Reporte explícito de ramas (BRDA) por crate reutilizando el lcov del gate + artefacto JSON en CI | DORA/SRE: cobertura observable |
| SPEC-0093 | `semantic_cache_persistence` | 6 | Sidecar versionado `<data>.cache.json` para el caché semántico (atómico, best-effort, sin claro en bases cifradas) | caché como derivado persistible 2026 |
| SPEC-0094 | `red_first_gate` | 6 | `cargo xtask red` + job PR `red-first`: los specs `planned`/`draft` deben tener sus tests en rojo | adversarial guardrails 2026 |
| SPEC-0095 | `mvp_doc_coherence` | 6 | `docs/MVP.md` alineado con las Olas 0–6 + guard de contenido (capacidades clave, sin límites superados) | doc-as-contract (fitness function) |
| SPEC-0096 | `query_pagination` | 7 | `LIMIT n OFFSET m` (y `OFFSET` sin `LIMIT`) en RQL, aplicado tras `ORDER BY` en escaneo/agregación/JOIN | Postgres/DuckDB |
| SPEC-0097 | `query_distinct` | 7 | `SELECT DISTINCT` (proyección completa) con dedupe antes de `OFFSET`/`LIMIT` | SQL:2016 |
| SPEC-0098 | `mutation_gate_schema` | 7 | Gate de mutación robusto a los dos esquemas de `outcomes.json` (dict legacy + cadena v25+); estado desconocido ⇒ exit 2 | cargo-mutants v27 (hallado por mutación adversarial de SPEC-0096) |
| SPEC-0099 | `left_join` | 7 | `LEFT [OUTER] JOIN` (y `INNER JOIN`) con fila exterior sin contraparte a `NULL` | SQL:2016 |
| SPEC-0100 | `llm_provider` | 7 | Provider LLM del harness: `local` (llama.cpp, dev, sin key) / `openai` (prod, `OPENAI_API_KEY`) / `ollama` legacy, seleccionable por entorno | llama.cpp + OpenAI |
| SPEC-0101 | `derived_index_compaction` | 7 | `reap` reconstruye HNSW/CSR/FTS desde filas vivas (sin entradas huérfanas) | SPEC-0085 (deuda) |
| SPEC-0102 | `dml_returning` | 7 | `RETURNING *\|<cols>` en `INSERT`/`UPDATE`/`DELETE` | SQL:2016 |
| SPEC-0103 | `outer_cross_join` | 7 | `RIGHT`/`FULL`/`CROSS JOIN` (dos tablas, una igualdad o cartesiano) | SQL:2016 |
| SPEC-0104 | `multi_index` | 7 | Varios índices secundarios por tabla (una columna cada uno); catálogo v3/v4 con lectura v1/v2 | SQL:2016 |

**Secuencia crítica**: Ola 0 en paralelo (SPEC-0076 en la fachada ∥
SPEC-0077 en `ruscadb-txn`) → Ola 1 en paralelo (0078 ∥ 0079 ∥ 0084) →
Ola 2 (0080 ∥ 0085/0086, después 0081 en solitario por tocar el WAL) →
Ola 3 (0082) → Ola 4 (0087 ∥ 0088 ∥ 0083) → Ola 5 (flujos P0: 0089 ∥ 0090) →
Ola 6 (producto/frontera + proceso + coherencia del MVP: 0091 ∥ 0092 ∥ 0093 ∥ 0094 ∥ 0095) →
Ola 7 (cierre de límites del MVP: 0096 …).
Cada cierre de ola exige T1
completo + commit + CI verde antes de abrir la siguiente.

---

## Estado de implementación

> Actualizado con el loop SPEC-0051..0075 (todas implementadas y trazadas),
> incluidos el spike DataFusion SPEC-0060 (ADR-013), el gate T2 SPEC-0061, el
> hardening operativo SPEC-0062, el híbrido SPEC-0063, las líneas futuras
> SPEC-0064..0068, las correcciones de la retrospectiva 3 (SPEC-0069..0071) y
> las 4 líneas de frontera de la retrospectiva 4 (SPEC-0072..0075: ColBERT con
> hash embeddings, audit persistente, overflow pages, MCP write/resources).
> Los estados de `specs/*.md` están normalizados a `implemented` (75/75) y el
> contrato SDD (`cargo xtask contract`) los valida bidireccionalmente.
> **Plan de producción (2026-10-12)**: la auditoría *readiness* concluyó
> «NO apto para producción» y abre las **Olas 0–4 (§8.1)** con 13 specs
> SPEC-0076..0088. **Olas 0–4 CERRADAS (2026-10-13)**: las 13 specs están
> `implemented` y trazadas (**386 AC**), incluidas las dos últimas dentro del
> análisis por flujos de trabajo: SPEC-0087 (examples ejecutables + guía de
> API, smoke por subproceso) y SPEC-0088 (session/auth en MCP + keystore
> KMS-lite con rotación). El mismo análisis (3 especialistas en paralelo)
> dejó **P0 de proceso** no resueltos en «Líneas futuras»: releases/tags
> automáticos, branch-coverage en el gate, job MSRV, code review
> multi-agente y gate RED-first (CHANGELOG «Retrospectiva 5.ª»).
> **Ola 5 (2026-10-14)**: dos P0 de proceso cerrados — SPEC-0089
> (releases/tags + validación CHANGELOG/commits) y SPEC-0090 (job MSRV 1.89).
> **Ola 6 (2026-10-14)**: SPEC-0091
> (`Database::update` estructurado + tools MCP `update`/`delete` con RBAC
> delegado y sin SQL en el adapter), SPEC-0092 (reporte explícito de ramas
> BRDA por crate + artefacto en CI), SPEC-0093 (persistencia del caché
> semántico en `<data>.cache.json`, best-effort y sin claro en bases cifradas)
> y SPEC-0094 (`cargo xtask red` + job PR `red-first`: evidencia test-first
> para specs en curso) y SPEC-0095 (`docs/MVP.md` alineado con las Olas 0–6 +
> guard de contenido que evita drift silencioso).
> **Ola 7 (2026-10-14)**: cierre de límites del MVP — SPEC-0096 (paginación
> `LIMIT ... OFFSET`), SPEC-0097 (`SELECT DISTINCT`), SPEC-0098 (gate de
> mutación robusto; MS_diff real 100 %), SPEC-0099 (`LEFT [OUTER] JOIN`),
> SPEC-0100 (provider LLM del harness: llama.cpp local / OpenAI prod),
> SPEC-0101 (compactación de índices derivados), SPEC-0102 (`RETURNING` en DML),
> SPEC-0103 (`RIGHT`/`FULL`/`CROSS JOIN`), SPEC-0104 (varios índices
> secundarios por tabla) y SPEC-0105 (`rollback` en modo cifrado: restaura el
> último estado confirmado desde el WAL sin tocar disco).
> El resto de flujos P0 sigue en «Líneas futuras».
> Convención: ✅ implementado y
> trazado; ⏳ pendiente o desviado. La columna «Evidencia» apunta a las specs
> SDD cuyos AC están cubiertos por tests `test_ac_*` y verificados por
> `cargo xtask trace`.

| Área | Estado | Evidencia (specs) |
|---|---|---|
| F0 — Fundación (workspace, gates T1/T3, `unsafe`, supply chain) | ✅ | SPEC-0016, SPEC-0033, SPEC-0046, SPEC-0061 |
| F1 — Storage/WAL/MVCC (dominio, buffer pool, WAL, snapshot isolation) | ✅ | SPEC-0001, SPEC-0002, SPEC-0003, SPEC-0004, SPEC-0018, SPEC-0019, SPEC-0022, SPEC-0025, SPEC-0027, SPEC-0053, SPEC-0055, SPEC-0056, SPEC-0064 |
| F2 — Query engine / RQL (parser, IR, DML, analítica) | ✅ | SPEC-0005, SPEC-0012, SPEC-0015, SPEC-0017, SPEC-0036, SPEC-0040, SPEC-0043, SPEC-0044, SPEC-0051, SPEC-0052, SPEC-0054, SPEC-0063, SPEC-0065 |
| F3 — Índices y grafos (HNSW, FVS/iFVS, CSR, BM25, B+tree) | ✅ | SPEC-0006, SPEC-0007, SPEC-0014, SPEC-0020, SPEC-0021, SPEC-0024, SPEC-0034, SPEC-0037, SPEC-0041, SPEC-0047, SPEC-0048, SPEC-0058 |
| F4 — Multimodal / IA / time-series | ✅ | SPEC-0008, SPEC-0009, SPEC-0029, SPEC-0032, SPEC-0035, SPEC-0038, SPEC-0039, SPEC-0049, SPEC-0057, SPEC-0067 |
| F5 — Bindings (C-ABI, Python, Node, WASM) | ✅ | SPEC-0010, SPEC-0023, SPEC-0026, SPEC-0068 |
| F6 — Hardening / Release (cifrado, MVP, CI, differential) | ✅ | SPEC-0011, SPEC-0013, SPEC-0030, SPEC-0031, SPEC-0042, SPEC-0045, SPEC-0059, SPEC-0062, SPEC-0066 |
| Aceptadas pendientes (spec escrita, sin implementar) | ✅ | Ninguna: SPEC-0060/0061/0062 cerraron el ciclo. |
| **Roadmap a producción — Olas 0–4 (SPEC-0076..0088)** | ✅ 13/13 | Olas 0–4 cerradas (2026-10-13): SPEC-0076 (lock cross-proceso), 0077 (migración forward-only), 0078 (API stability + semver CI), 0079 (cobertura multi-scope core/txn/wal), 0084 (ops docs + SECURITY), 0080 (spans tracing + metrics OFF), 0085 (free-list persistente + GC de derivados), 0086 (catálogo sin techo 64 KiB, formato v2 overflow), 0081 (group commit greedy-pipelined + FsyncPolicy + crash-harness), 0082 (gates SLO Mann-Whitney/bootstrap/A-A + slo.yml), 0083 (embeddings estáticos model2vec-rs + enmienda ADR-016), 0087 (examples ejecutables + `docs/api_guide.md`, smoke por subproceso), 0088 (session/auth MCP `-32001` + keystore KMS-lite con rotación). **386 AC trazados**. |
| **Ola 5 — flujos P0 (SPEC-0089..0090)** | ✅ 2/2 | Cierra 2026-10-14: SPEC-0089 (automatización de releases/tags + validación CHANGELOG/commits: `cargo xtask check-commits`/`cargo xtask check-changelog`, job `commits` en PR, `release.yml` con SBOM) y SPEC-0090 (job `msrv` 1.89 en CI). |
| **Ola 6 — escritura MCP + caché persistente + BRDA + RED-first + MVP doc (SPEC-0091..0095)** | ✅ 5/5 | Cierra 2026-10-14: SPEC-0091 (`Database::update(table, id, scalars)` + tools MCP `update`/`delete` read_write-only con RBAC delegado); SPEC-0092 (reporte de ramas BRDA por crate + artefacto JSON en CI); SPEC-0093 (sidecar `<data>.cache.json`: restauración best-effort, invalidación por mutación y omisión en bases cifradas); SPEC-0094 (`cargo xtask red` + job PR `red-first` con `scripts/red_first_gate.py`); SPEC-0095 (`docs/MVP.md` coherente con las Olas 0–6 + guard de contenido). |
| **Ola 7 — cierre de límites del MVP (SPEC-0096…0105)** | ✅ 10/10 | 2026-10-14/16: SPEC-0096 (paginación `LIMIT/OFFSET`), SPEC-0097 (`SELECT DISTINCT`), SPEC-0098 (gate de mutación robusto; MS_diff 100 %), SPEC-0099 (`LEFT [OUTER] JOIN`), SPEC-0100 (provider LLM del harness: llama.cpp local / OpenAI prod), SPEC-0101 (compactación de índices derivados tras `reap`), SPEC-0102 (`RETURNING` en DML), SPEC-0103 (`RIGHT`/`FULL`/`CROSS JOIN`), SPEC-0104 (varios índices secundarios por tabla; catálogo v3/v4 con lectura v1/v2) y SPEC-0105 (`rollback` en modo cifrado: replay del WAL con la clave de apertura, sin tocar disco; límite retirado de `docs/MVP.md`). **448 AC trazados**. Pendiente: JOIN con `WHERE`/`ORDER BY`, KMS/HSM externo (Ola 8); `MERGE` SQL:2003 fuera de alcance. |
| **Ola 8 — cierre de límites del MVP (SPEC-0106…0108)** | ✅ 3/3 | 2026-10-17/21: SPEC-0106 (pool acotado en modo cifrado: overlay `page_id → (lsn, offset)` + materialización perezosa desde commit records; `rollback` sin `replay()`; límite del pool retirado de `docs/MVP.md`, sustituido por «WAL sin checkpoint en cifrado») y **SPEC-0107** (`INSERT … ON CONFLICT (cols) DO NOTHING | DO UPDATE SET col = literal | excluded.col` con `RETURNING`; ambigüedad atómica; sin keywords nuevos). **464 AC trazados**. SPEC-0108 (`JOIN` con `WHERE`/`ORDER BY`) cerrado. Ola 8 completa. |
| **Ciclo frontier 44 (follow-ups viables)** | ? | 2026-12-02: SPEC-0222 cursores fase 2, SPEC-0223 spill RIGHT/FULL, SPEC-0224 pgwire auth/TLS, SPEC-0225 CAST/CONCAT y SPEC-0226 ORDER BY top-k; 14 ACs nuevos. |
| **Ciclo frontier 43 (gaps pesados)** | ? | 2026-12-02: research SOTA + SPEC-0215..0221 implementadas y verificadas: WASM/navegador, HNSW bulk, cursores, spill de join, Flight, adapters locales y evidencia PQC. |
| **Ciclo frontier 42 (AST completo)** | ✅ | 2026-12-02: prepared reutiliza AST para SELECT con joins/agregados/subconsultas/set-ops/CTE, DML y ON CONFLICT. |
| **Ciclo frontier 41 (SBOM)** | ✅ | 2026-12-01: SBOM CycloneDX desde `cargo metadata` y publicación como asset del release. |
| **Ciclo frontier 40 (page reclamation + IPC)** | ✅ | 2026-12-01: `drop_index`/`drop_table` liberan heap+índices a la free-list, `create_table` reutiliza páginas e `insert_arrow_ipc` ingesta stream/file atómico. |
| **Ciclo frontier 39 (bindings + SBOM)** | ✅ | 2026-12-01: wrappers batch Python/Node y SBOM CycloneDX como asset del release. |
| **Ciclo frontier 38 (release checklist)** | ✅ | 2026-11-30: SPEC-0213 checklist + benchmarks + gate offline de release; tag/push declarados como operativos. |
| **Ciclo frontier 37 (write path + prepared)** | ✅ | 2026-11-30: SPEC-0212 `begin`/`insert_batch` con un commit y un build por lote + JSONL spill + Arrow + HNSW `insert_batch`; SPEC-0211 prepared en C-ABI (LRU 128, params tipados, AST para SELECT/DML simples) + wrappers Python/Node. |
| **Ciclo frontier 36 (streaming)** | ✅ | 2026-11-05: SPEC-0210 `execute_stream` con callback y parada temprana, memoria O(1) para SELECT simple; formas materializantes rechazadas con `execute()`. |
| **Ciclo frontier 35 (DDL RQL)** | ✅ | 2026-11-05: SPEC-0209 `DROP INDEX tabla.columna` y `DROP TABLE tabla` en lexer/AST/parser/executor/WASM; idempotente. |
| **Ciclo frontier 34 (release/instalación)** | ✅ | 2026-11-05: SPEC-0208 validador offline target→asset, fallback git en instaladores y docs con `--dry-run`; el tag `v*` queda como acción operativa. |
| **Ciclo frontier 33 (drop table)** | ✅ | 2026-11-04: SPEC-0207 `drop_table` (catálogo, idempotente, limpia índices/primary/stats/plan cache); recrear limpio. |
| **Ciclo frontier 32 (ANALYZE RQL)** | ✅ | 2026-11-04: SPEC-0206 `ANALYZE <tabla>` en lexer/AST/parser/executor/WASM; requiere write y refresca stats. |
| **Ciclo frontier 31 (drop index)** | ✅ | 2026-11-04: SPEC-0205 `drop_index` (catálogo, idempotente, invalida stats/plan cache); EXPLAIN cae a FullScan y recrear funciona. |
| **Ciclo frontier 30 (explain analyze)** | ✅ | 2026-11-04: SPEC-0204 `explain_analyze` con filas/tiempo reales; cardinalidad de join con stats (`JOIN_ESTIMATED_ROWS`) y ANALYZE invalida planes sin tirar stats ajenas. |
| **Ciclo frontier 29 (plan cache)** | ✅ | 2026-11-04: SPEC-0203 caché de planes LRU (64) con invalidación por DML/ANALYZE/DDL y contadores hits/misses; EXPLAIN siempre planifica. |
| **Ciclo frontier 28 (spec metadata)** | ✅ | 2026-11-04: 130 specs sin `maturity` normalizadas a `real`; `check-specs` exige el campo (197/197 reales). Madurez de docs a L3. |
| **Ciclo frontier 27 (cost planner)** | ✅ | 2026-11-04: SPEC-0201 stats (`Database::analyze`, histograma, sidecar atómico, invalidación), planner por coste (`IndexScan`/`FullScan`), join `IndexNestedLoop`/`HashJoin` por coste y EXPLAIN con `ESTIMATED_ROWS`/`COST`/`STRATEGY`/`STATS`. |
| **Ciclo frontier 26 (metrics security)** | ✅ | 2026-11-04: SPEC-0202 Bearer auth con comparación constante + TLS opcional (`metrics-http-tls`, rustls/ring, fail-closed, `close_notify`); tests AC-0202-01..04 y docs de operación. SPEC-0201 (cost planner + stats) sigue propuesta. |
| **Ciclo frontier 22 (docs)** | ✅ | 2026-11-03: índice Diátaxis + fuentes canónicas, archivo histórico, roadmap con TOC/estado sin duplicación, README sin conteos volátiles y gate `check_docs.py` (enlaces/rutas/fences/índice) en CI y T1 (SPEC-0199). |
| **Ciclo frontier 21 (cobertura local)** | ✅ | 2026-11-03: rustup + `llvm-tools-preview` (1.97.1 pin y 1.99.0); `cargo llvm-cov --no-clean` sobre core/txn/wal + facade → core 84.9 %, txn 97.0 %, wal 94.0 %, gate PASS. Fix de rutas Windows en `coverage_gate.py` + test de regresión. |
| **Ciclo frontier 20 (robustez)** | ✅ 9 ítems | 2026-11-03: saneo de nombres Prometheus + request HTTP incremental + sockets bloqueantes; `bench-gate` con umbrales validados y tope JSON 8 MiB; `open_database`/`withDatabase` con cierre garantizado; conformance CI ubuntu+windows; `retired_len` ante mutex envenenado; `scripts/check_disk.py`; guard CI del job conformance. |
| **Ciclo frontier 19 (auditoría SPEC-0194..0198)** | ✅ 3 huecos | 2026-11-03: research trail en `docs/research/frontier-2026-11-03-spec-audit.md`. **SPEC-0196** fixture tipado Float/Text/Bool/NULL + caso de error y normalización JCS de flotantes (AC-0196-05); **SPEC-0198** gate endurecido contra cobertura reducida/entradas inválidas (AC-0198-05); **SPEC-0194** gate determinista N/2N/4N por conteo de comparaciones (AC-0194-04). **SPEC-0197** 405 + registry vivo + límite de concurrencia (AC-0197-04/05). Hash py/node `c66d25c5…`. |
| **Ciclo frontier 17 (SPEC-0194..0198)** | ✅ 5/5 | Auditoría de madurez (`docs/RuscaDB-maturity.md`): **SPEC-0194** sets en hot paths (O(n²)→O(n log n)), **SPEC-0195** reclaim `aborted` MVCC vía `reap`, **SPEC-0196** conformance Python/Node con hash común + tamper gate en CI y WASM parse-level, **SPEC-0197** endpoint HTTP Prometheus, **SPEC-0198** recall@10/grafos/SQL y gate `xtask bench-gate`. |
| **Ciclo frontier 16 (SPEC-0180, SPEC-0193)** | ✅ 2/2 | SPEC-0180 (ML-KEM-768 FIPS 203 con libcrux-ml-kem verificado + híbrido X25619 + keystore + KAT ACVP; feature OFF por defecto) y SPEC-0193 (aristas con payload JSON + `ts_unix`, `ON CONFLICT`, tabla interna `__ruscadb_edge_meta` y rollback MVCC observable). |
| **Ciclo frontier 10–14 (SPEC-0187..0192)** | ✅ 6/6 | 2026-11-02: SPEC-0187 (CRDT bytes + `last_tx_id` + manifiesto `FEATURES`), SPEC-0188 (`doctor` + métricas), SPEC-0189 (`max_result_rows` + `query_timeout_ms`), SPEC-0190 (conformance baseline), SPEC-0191 (`migrate --db check`), SPEC-0192 (`cargo xtask gc` de artefactos regenerables). Además SPEC-0162/0163/0165/0185/0186 pasan a `implemented`: tablas derivadas, CTE recursivo, ventanas `OVER`, `RELATE` + paths BFS y `execute_script` (`LET`/`IF`/`RETURN`). |
| Líneas futuras (sin spec aún) | ⏳ | **Flujos (análisis 2026-10-13, P0 — resto)**: code review multi-agente cableado (FF-11); retro T2-LLM-judge programada. **Producto**: modelo cross-encoder entrenado (requiere runtime ML, ver ADR-016; alternativa estática en SPEC-0083). **Alternativas evaluadas 2026-11-03** (spill hash join, sort-merge, streaming, pgwire TCP, KMS/HSM, mdBook/Vale/EN): ver `docs/RuscaDB-backlog.md` § Alternativas. **Propuestas formales**: SPEC-0201 (cost planner + stats) y SPEC-0202 (TLS/auth del scrape). |
| Fachada `ruscadb` (ergonomía + GC) | ✅ | SPEC-0028 |
| Documentación de estado y release | ✅ | SPEC-0050 |
| **Motor SQL DataFusion (ADR-001)** | ✅ | **Resuelto (ADR-013)**: el motor propio RQL se mantiene como decisión consciente y el overlap con ADR-001 se cierra con un spike `TableProvider` opcional (feature `datafusion`, OFF por defecto, SPEC-0060) que demuestra paridad SQL sin cambiar el runtime por defecto. |

---

## 9. Registro de riesgos técnicos

| ID | Riesgo | Prob | Impacto | Mitigación | Gate |
|---|---|:---:|:---:|---|---|
| R1 | Corrupción cross-capa por crash mid-commit | Media | Crítico | WAL 2-fases + publish atómico + replay idempotente | crash-injection en cada frontera, 0 pérdida |
| R2 | Torn write en tail del WAL | Alta | Alto | CRC32C + truncado al último frame válido | fault-injection 3 tear × 2 durable |
| R3 | Explosión de RAM del grafo HNSW | Alta | Alto | budget duro + PQ/IVF fallback + backpressure | test de footprint hasta budget |
| R4 | Recall bajo con filtros selectivos | Alta | Alto | FVS híbrida por selectividad + iFVS + PCA | bench QPS-recall por bin |
| R5 | MVCC bloat | Media | Medio | reaper `low_watermark_tx` + compaction | medir espacio muerto |
| R6 | Conflicto write-write en SI | Media | Medio | first-committer-wins + retry; SSI futuro | test de contención c=64 |
| R7 | GC de blobs vs commit en vuelo | Baja | Crítico | barrier: solo refcount=0 y lsn < low_watermark | test de carrera GC-commit |
| R8 | Incompatibilidad DataFusion/Lance/Arrow | Media | Alto | pin SemVer + UPG mesa de trabajo + adapters | suite de contrato entre adapters |
| R9 | Full scan accidental | Media | Medio | planner advierte scans > umbral; paths declarativos | lint de queries + EXPLAIN gate |
| R10 | mmap agota address space 32-bit | Baja | Alto | requerir 64-bit; fallback read syscalls | check de arquitectura en `open` |
| R11 | Compaction bloquea writes | Media | Medio | compaction incremental/background + preempción | p99 write durante compaction |
| R12 | Deriva de esquema/modelo de embeddings | Media | Medio | `schema_version` inmutable + vectores por `model_id` | test add-column online |

**Invariantes globales:** SI-1 (commit ack'd recuperable exacto), SI-2 (todo
vector con `model_id/dim/metric`), SI-3 (blob nunca borrado si referenciado),
SI-4 (buffer pool ≤ budget).

---

## 10. Referencias (canon RSF/FRS)

- SDAD — arXiv:2608.20341. AdverTest — arXiv:2602.08146. MutGen — arXiv:2506.02954.
- iFVS — arXiv:2607.22922. pHNSW — ASP-DAC'26. WAL en Rust — arXiv:2507.13062.
- Apache DataFusion — https://datafusion.apache.org. Lance/LanceDB — https://lancedb.com.
- SurrealDB (grafo+vector) — https://surrealdb.com. Apache Arrow — https://arrow.apache.org.
- `cargo-mutants` v27.1.0 — https://mutants.rs. `proptest` 1.11 — https://docs.rs/proptest.
- Candle (HF) — https://github.com/huggingface/candle. Rust API Guidelines — https://rust-lang.github.io/api-guidelines.
- Skills aplicados: `atdd-spec`, `agent-rigor`, `rust-lang`, `architecture`, `security-audit`.
- Documento base (histórico): `docs/archive/2026-10-06-generalidades.md`.

---

## Historial de olas (registro; el estado vive en las fuentes canónicas)

> **Nota de lectura:** las Olas 11–13 conservan renumeraciones históricas y
> entradas solapadas. No son fuente de verdad por spec; para el estado exacto
> usa [specs-index](specs-index.md) y [gap-register](RuscaDB-gap-register.md).

## Ola 9 - Frontier (SPEC-0109..0112)

- SPEC-0109 (MVCC concurrent readers: `open_readonly`, `RuscaError::ReadOnly`): implementado.
- SPEC-0110 (engine columnar opcional: `ColumnarTable`, feature `columnar`): implementado (real sin Arrow; formato propio `RCOL1` con ALP).
- SPEC-0111 (inferencia ONNX opcional: `OnnxModel`, feature `onnx`): implementado (real).
- SPEC-0112 (geoespacial basico: `Point`, feature `geo`): implementado (real).
- Features pure-Rust **on por defecto**; solo las de dependencias externas
  (`datafusion`, `pgwire-real`, `onnx-real`) quedan off. Ver
  `docs/RuscaDB-funcionalidades.md` §3.



## Ola 10 - Frontier II (SPEC-0121..0129)

- SPEC-0121 (zstd compression: `ZstdCompressor`, dep opcional `zstd`): implementado.
- SPEC-0122 (ts-retention: `RetentionPolicy`, TTL + downsampling): implementado.
- SPEC-0123 (fts-scoring: `FuzzyScorer`, BM25 + Levenshtein): implementado.
- SPEC-0124 (Arrow columnar: `ArrowColumnarTable`, dep opcional `arrow`): implementado.
- SPEC-0125 (IVF-PQ: `IvfPqIndex`, k-means por subespacio + codebooks + ADC + re-rank): implementado (real).
- SPEC-0126 (OpenTelemetry: `OtelExporter`, spans JSON): implementado.
- SPEC-0127 (pgwire real: `PgWireRealServer`, dep opcional `pgwire`): implementado (real codec; servidor TCP pendiente).
- SPEC-0128 (S3 backup: `S3Backup`, manifiesto + puerto `ObjectStore` + `LocalObjectStore`): implementado (real).
- SPEC-0129 (time-travel: `TimeTravel`, snapshot por tx_id): implementado.
- Features pure-Rust on por defecto; las de dependencias externas off (ver `docs/RuscaDB-funcionalidades.md` §3).

## Investigacion de frontera (2026-10-24)

Ver `docs/archive/2026-10-29-frontier-research.md` para el analisis historico de gaps vs.
estado del arte (redb, SurrealDB, LanceDB, DuckDB, SQLRite, Stoolap, MoteDB,
LLKV, Picovolt, FFS, Turso) y el plan de Olas 10-12.

### Ola 10 - Compresion + Retention + Fuzzy scoring (P0)
- SPEC-0121: zstd compression para WAL (optional dep `zstd`)
- SPEC-0122: retention policies para time-series (TTL + downsampling automatico)
- SPEC-0123: fuzzy scoring en FTS (BM25 + Levenshtein ranking)

### Ola 11 - Columnar + IVF-PQ + Observabilidad real (P1)
- SPEC-0124: Arrow columnar engine (optional dep `arrow`)
- SPEC-0125: IVF-PQ para vectores grandes
- SPEC-0126: OpenTelemetry OTLP exporter

### Ola 12 - Wire protocol + Backup + Time-travel (P2)
- SPEC-0127: PostgreSQL wire protocol real (pgwire crate)
- SPEC-0128: Checkpoint a S3 (backup/restore)
- SPEC-0129: Time-travel (read as of tx_id)

## Ola 11 - Robustez e interconexion (SPEC-0130..0135)

- SPEC-0130 (unificacion geo+spatial: RTree usa Point, KNN integrado): implementado.
- SPEC-0131 (unificacion pgwire: stub unificado, PgWireRealServer alias): implementado.
- SPEC-0132 (lexer escaped quotes: '' -> '): implementado.
- SPEC-0133 (tests adversariales: RQL, resiliencia, seguridad): implementado.
- SPEC-0134 (MVCC readers robustecidos: manifest last_committed_tx): implementado.
- SPEC-0135 (robustez general: clippy 1.99, fmt, gates): implementado.
- Features pure-Rust on por defecto; las de dependencias externas off (ver `docs/RuscaDB-funcionalidades.md` §3).


## Ola 12 - Frontier III (SPEC-0130..0145)

- SPEC-0130 (copy-on-write B+tree: CowBTree, snapshot isolation): implementado (real).
- SPEC-0131 (BEGIN CONCURRENT: multi-writer, ConcurrentTxnManager): implementado (real).
- SPEC-0132 (Lance format: LanceTable, multimodal columnar): implementado (real).
- SPEC-0133 (Single-file VLE: VleDatabase): implementado (real).
- SPEC-0134 (Sync protocol: SyncProtocol, checkpoint): implementado (real).
- SPEC-0135 (Copy-on-write branching: Branch, fork): implementado (real).
- SPEC-0136 (Geospatial projections: GeoPoint, Haversine): implementado.
- SPEC-0137 (SQL standard: WindowFunc, row_number): implementado (real).
- SPEC-0138 (Cost-based planner: CostEstimator): implementado (real).
- SPEC-0139 (KMS/HSM externo: KmsProvider, wrap/unwrap): implementado (real).
- SPEC-0140 (Stemming Snowball: SnowballStemmer): implementado (real).
- SPEC-0141 (Continuous aggregates: ContinuousAggregate): implementado (real).
- Features pure-Rust on por defecto; las de dependencias externas off (ver `docs/RuscaDB-funcionalidades.md` §3).


## Ola 13 - Frontier III (SPEC-0130..0160)

- SPEC-0130 (copy-on-write B+tree: CowBTree): implementado (real).
- SPEC-0131 (BEGIN CONCURRENT: ConcurrentTxnManager): implementado (real).
- SPEC-0132 (Lance format: LanceTable): implementado (real).
- SPEC-0133 (Single-file VLE: VleDatabase): implementado (real).
- SPEC-0134 (Sync protocol: SyncProtocol): implementado (real).
- SPEC-0135 (Copy-on-write branching: Branch): implementado (real).
- SPEC-0136 (Geospatial projections: GeoPoint, Haversine): implementado.
- SPEC-0137 (SQL standard: WindowFunc): implementado (real).
- SPEC-0138 (Cost-based planner: CostEstimator): implementado (real).
- SPEC-0139 (KMS/HSM: KmsProvider): implementado (real).
- SPEC-0140 (Stemming Snowball: SnowballStemmer): implementado (real).
- SPEC-0141 (Continuous aggregates: ContinuousAggregate): implementado (real).
- SPEC-0142 (Epoch-based reclamation: RcuDomain): implementado (real).
- SPEC-0143 (IVF clustering: IvfClusterer): implementado (real).
- SPEC-0144 (Prepared statements: PreparedStatement): implementado (real).
- SPEC-0145 (Materialized views: MaterializedView): implementado (real).
- SPEC-0146 (SIMD acceleration: SimdOps): implementado (real).
- SPEC-0147 (Async I/O: AsyncReader): implementado (real).
- SPEC-0148 (FTS proximity: ProximityMatcher): implementado (real).
- SPEC-0149 (Join reordering: JoinReorderer): implementado (real).
- SPEC-0150 (zstd real: ZstdReal): implementado (real).
- SPEC-0151 (OTLP real: OtelRealExporter): implementado (real).
- SPEC-0152 (R-tree splitting: RTreeSplit): implementado (real).
- SPEC-0153 (Backup verification: BackupVerifier): implementado (real).
- SPEC-0154 (Time-travel real: TimeTravelReal): implementado (real).
- SPEC-0155 (Query cache: QueryCache): implementado (real).
- SPEC-0156 (Schema evolution: SchemaEvolution): implementado (real).
- Features pure-Rust on por defecto; las de dependencias externas off (ver `docs/RuscaDB-funcionalidades.md` §3).


## Ola 14 - Frontier IV (SPEC-0161..0180) — madurez: 20 reales, 0 placeholder (ML-KEM implementado; feature off por defecto)

Todos los modulos reales estan **cableados** a su adapter (page manager, txn,
sync, HNSW, planner, TS, columnar, FTS): ver la tabla de
`docs/RuscaDB-gap-register.md` §5 y `docs/adr/ADR-0180-post-quantum.md`
para la decision sobre ML-KEM.

Implementados (20 reales; TDD adversarial + mutation, features pure-Rust on por defecto):

- SPEC-0161 (RQL expression language: RqlExprEngine): implementado (real).
- SPEC-0162 (RQL subqueries: RqlSubquery): implementado (real).
- SPEC-0163 (RQL CTE: RqlCte): implementado (real).
- SPEC-0164 (RQL set operations: RqlSetOps): implementado (real).
- SPEC-0165 (RQL window functions: RqlWindowFuncs): implementado (real).
- SPEC-0166 (Prepared statements real: PreparedStmtReal): implementado (real).
- SPEC-0167 (Page checksums: PageChecksum): implementado (real).
- SPEC-0168 (Segmented WAL: SegmentedWal): implementado (real).
- SPEC-0169 (MVCC GC real: MvccGcReal): implementado (real).
- SPEC-0170 (SSI: SsiTracker): implementado (real).
- SPEC-0171 (RaBitQ: RabitqQuantizer): implementado (real).
- SPEC-0172 (ACORN: AcornSearch): implementado (real).
- SPEC-0173 (Persistent HNSW: PersistentHnsw): implementado (real).
- SPEC-0174 (Learned index: LearnedIndex): implementado (real).
- SPEC-0175 (ALP: AlpCompressor): implementado (real).
- SPEC-0176 (FastLanes: FastLanes): implementado (real).
- SPEC-0177 (BlockMax WAND: BlockMaxWand): implementado (real).
- SPEC-0178 (Gorilla TS: GorillaTs): implementado (real).
- SPEC-0179 (CRDT sync: CrdtSyncReal): implementado (real).
- SPEC-0180 (Post-quantum: ML-KEM-768 + híbrido X25619 con libcrux-ml-kem verificado + KAT ACVP): implementado (feature off por defecto; ADR-0180).

## Ola 15 - Cierre de stubs (SPEC-0113/0131/0136/0137/0139/0150/0151) - madurez: 7 reales, 0 stubs

Los siete stubs residuales de storage/protocolo pasan a implementacion real
con tests de aceptacion que verifican comportamiento (no solo la firma):

- SPEC-0113 (pgwire): codec wire v3 big-endian + `handle_query`; el servidor
  TCP es adapter del consumidor (no se simula).
- SPEC-0131 (BEGIN CONCURRENT): `ConcurrentTxnManager` sobre `TxnManager`,
  conflictos first-committer-wins.
- SPEC-0136 (Lance format): contenedor columnar propio `RLNC1` (no compatible
  con Lance; ALP/FastLanes viven en modulos separados).
- SPEC-0137 (single-file VLE): `RUSCVLE1` con checksum FNV-1a y validacion de
  cotas.
- SPEC-0139 (COW branching): `BranchManager` sobre treap persistente,
  `fork_from` `O(1)`.
- SPEC-0150 (SIMD): acumuladores independientes + Neumaier, sin intrinsics.
- SPEC-0151 (async I/O): `Future`/`poll_read` en memoria, sin Tokio.

## Ola 16 - KNN por estrategia y columnar en disco (SPEC-0181)

- **RQL**: `KNN ... USING AUTO|QUANTIZED|FILTERED|EXACT`; `USING` no reserva
  palabra clave (compatibilidad con columnas existentes). `EXACT` es el oraculo
  brute-force; `FILTERED` cablea ACORN y `QUANTIZED` el ANN RaBitQ + re-rank.
- **ABI**: `ruscadb_search_quantized` y `ruscadb_search_filtered` (JSON de
  resultados, `RC_DOMAIN_ERROR`/`RC_NULL_POINTER`/`RC_BUFFER_TOO_SMALL`).
- **Columnar en disco**: `RCOL1` con ALP para flotantes, FOR + bit-packing para
  enteros, etiquetado para texto/NULL/bool y escritura atomica.
- **Politica**: `post-quantum` sale de `default` (ML-KEM solo se compila con
  `--all-features` o la feature explicita).


## Ola 17 - Expresiones RQL, APIs P1 y guards en Rust (SPEC-0182)

- **P0**: `SUM/AVG/MIN/MAX(CASE ...)` y literales booleanos (`TRUE/FALSE`),
  columna booleana desnuda e `IS [NOT] TRUE|FALSE` (SPEC-0182).
- **P1**: `ColumnarTable::{write_rcol1, read_rcol1}`,
  `Database::with_isolation(IsoLevel)` (`ReadCommitted`/`Snapshot`/`Serializable`) e
  `insert_with_vector`/`insert_with_embedding` (KNN sobre filas relacionales).
- **Refactor**: `executor.rs` (1836 lineas) dividido en `executor/{mod,budget,plan,
  execute,knn,eval,rows,aggregate}.rs`; `cargo xtask` asume los guards
  `check-architecture`, `check-unsafe`, `check-specs`, `gen-specs-index`,
  `mutation-score`, `check-commits` y `check-changelog` (Rust, sin Python de
  produccion). Python queda solo para coverage/SLO/LLM/CI-YAML.


## Ola 18 - Lógica 3VL, prepared API y dedup lineal (SPEC-0183/0184)

- **SQL 3VL**: `OR`, `NOT`, `IS [NOT] NULL` y `NULL` literal con tablas de
  Kleene; `WHERE` solo conserva `TRUE`. Evaluación `O(n·|φ|)`.
- **DISTINCT**: clave canónica + `BTreeSet` (`O(n·k·log n)`) en lugar de
  `Vec::contains` (`O(n²·k)`).
- **Prepared API**: `Database::{prepare, prepare_typed, execute_prepared}` con
  `ParamValue` y `plan_cache_key`; el cliente no concatena SQL.
- **Errores**: `RuscaError::code()` estable (`RQL_PARSE`, `COLUMN_NOT_FOUND`,
  `TYPE_MISMATCH`, ...).
- **Investigación**: `docs/research/frontier-2026-11-01.md` (Kleene, SQL:2023,
  protocolo extendido de PostgreSQL, WCOJ como siguiente frontera).


## Ola 19 - Auditoría de specs y cableado RQL (SPEC-0161/0164)

- **SPEC-0161 cableada**: `IN`/`BETWEEN`/`LIKE`/`ILIKE`/`COALESCE`/`NULLIF`
  en parser/executor con 3VL real; `LIKE` DP `O(m·n)`.
- **SPEC-0164 cableada**: `UNION [ALL]`/`INTERSECT`/`EXCEPT` como
  `Statement::SetOp` con clave canónica `O((n+m)·k·log(n+m))`.
- **Auditoría honesta**: `SPEC-0162` (subqueries), `SPEC-0163` (CTE) y
  `SPEC-0165` (window functions) eran helpers sin parser; se reclasifican a
  `accepted`/`stub` hasta cablearlas.
- `CAST`/`CONCAT` quedan fuera de alcance de SPEC-0161.


## Ola 20 - Paridad SurrealDB (SPEC-0185/0186, implementadas)

- Investigación `docs/research/surrealdb-2026-11-02.md` (RELATE, graph paths,
  LET/IF/RETURN, LIVE fuera de alcance).
- **SPEC-0185** implementada: `RELATE` + navegación `->label->` con BFS `O(V+E)`.
- **SPEC-0186** implementada: `LET`/`IF`/`RETURN` con contexto por query.

## Ola 22 - Matriz de features y fallbacks (2026-12-23, SPEC-0261)

- **Compilacion**: `ruscadb` compila con `--no-default-features` y con cada
  una de las 77 features individuales; `FEATURES` y las implicaciones de
  `Cargo.toml` quedan alineadas y cubiertas por tests.
- **Fallbacks**: KNN cuantizado/filtrado (exacto/FVS), GC MVCC
  (`deleted_tx < watermark`) y `page_fingerprint` (`crc32c`) conservan el
  contrato sin la feature opcional; el resto de APIs dependientes de feature
  queda gateado.
- **Evidencia**: `crates/ruscadb/tests/feature_matrix.rs` (3 ACs) y
  `docs/research/frontier-2026-12-23-feature-matrix-fallbacks.md`.

## Ola 23 - xtask como guardian: complejidad, higiene y features (2026-12-23, SPEC-0262)

- **Complejidad (FF-06)**: `cargo xtask check-complexity [--update]` mide
  lineas y complejidad ciclomatica simple por funcion de produccion; umbrales
  `[complexity]` en `architecture.toml` (60/10) y baseline
  `complexity-baseline.txt` que solo baja (157 funciones congeladas).
- **Higiene**: `cargo xtask check-hygiene` prohibe `unwrap`/`expect`/`panic!`/
  `todo!`/`unimplemented!`/`dbg!` fuera de `#[cfg(test)]`; `missing_docs`,
  `unwrap_used` y `expect_used` pasan a `deny` en `[workspace.lints]`.
- **Features**: `cargo xtask check-features` valida `FEATURES` (77) contra
  `[features]`, `default` e implicaciones sin compilar.
- **Evidencia**: `crates/xtask/tests/guardians.rs`, 5 ACs y research
  `docs/research/frontier-2026-12-23-xtask-quality-ratchets.md`.

## Ola 24 - Seguimiento del guardian xtask (2026-12-23, SPEC-0263)

- **Duplicacion**: `cargo xtask check-duplication [--update]` con ventana de
  12 lineas normalizadas, baseline `duplication-baseline.txt` (0 pares tras
  deduplicar `eval.rs`, unificar `topk`-`join` y factorizar wrappers FFI).
- **Complejidad**: el escaner distingue `||` de closure vacia; baseline
  157 -> 128 funciones (19 entradas cerradas: helpers en `xtask`, `eval.rs`,
  `ts_api`, `dml`, `prepared_api`, `parser` y refactors de `guards`/`main`).
- **API publica**: `api-baseline.json` y
  `cargo xtask api-manifest --check api-baseline.json` en T1/release/docs.
- **Decisiones**: coverage/branch y cargo-deny siguen en sus jobs de CI ya
  cableados (no se duplican en xtask); evidencia de suite completa y
  `cargo mutants` en `docs/verification.md`.

## Estado actual (2026-12-23)

- 25 crates, 260 specs (259 `implemented` + 1 `proposed`), 883 ACs trazados.
- **Fuente de verdad de madurez**: `docs/RuscaDB-gap-register.md` (tabla por
  spec, stubs declarados y gaps residuales). Este documento no duplica ese
  estado para evitar drift.
- Madurez declarada: **260 specs (259 `implemented` + 1 `proposed`), 259 `real` + 0 `stub` + 1 `placeholder`** (ML-KEM implementado; feature off por defecto, ver
  `docs/adr/ADR-0180-post-quantum.md`).
- Contratos de dependencia declarados en `architecture.toml` (obligatorio).

---

*Fin del documento. El estado vigente se consulta en los enlaces de cabecera.*
