<!-- hand-maintained README: do NOT regenerate with SWARMIND deploy_all.py;
     run it with `--sync-only` for this project. See AGENTS.md. -->

<p align="center">
  <img src="docs/assets/ruscadb-logo.svg" width="96" height="96" alt="RuscaDB logo">
</p>

<h1 align="center">RuscaDB</h1>

<p align="center">
  <strong>Embedded, multi-model and multimodal database written in Rust</strong><br>
  — <em>“SQLite for AI, graphs and multimedia”</em>.<br>
  <strong>Small. Omnivorous. Indestructible.</strong>
</p>

<p align="center">
  <a href="https://github.com/MauricioFCC/RuscaDB/actions/workflows/ci.yml"><img src="https://github.com/MauricioFCC/RuscaDB/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://deps.rs/repo/github/MauricioFCC/RuscaDB"><img src="https://deps.rs/repo/github/MauricioFCC/RuscaDB/status.svg" alt="dependencies up to date"></a>
  <a href="https://www.rust-lang.org"><img src="https://img.shields.io/badge/rust-2024%20edition-orange.svg" alt="Rust 2024 edition"></a>
  <a href="rust-toolchain.toml"><img src="https://img.shields.io/badge/MSRV-1.89-informational.svg" alt="MSRV 1.89"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue.svg" alt="License Apache-2.0"></a>
</p>

RuscaDB runs **in-process** (no server, no network, no daemon) and stores
relational, document, graph, vector and time-series data plus multimodal blobs in
a single database directory, queried through **one extended-SQL language (RQL)**.

> **Status: early development (`0.1.0`, unreleased).** The workspace spans
> **23 crates**. Current spec/AC/test evidence lives in
> [`docs/specs-index.md`](docs/specs-index.md),
> [`docs/verification.md`](docs/verification.md) and the
> [documentation map](docs/README.md). The engine is under active construction;
> public APIs may change. Design source of truth:
> [`docs/RuscaDB-roadmap.md`](docs/RuscaDB-roadmap.md) and
> [`CHANGELOG.md`](CHANGELOG.md).

## Highlights

- **Multi-model, one record.** A single physical `Record` projects onto five
  models (relational, document, graph, vector, time-series) plus multimodal
  (`blob` + `embedding`). One storage, many indexes.
- **Durability without a server.** A global write-ahead log (CRC32C frames,
  torn-write recovery) with **MVCC snapshot isolation** and a versioned,
  atomically-written manifest.
- **Search built in.** HNSW vector index with hybrid filtered search
  (pre/in/post by selectivity), CSR graph traversal, BM25 full-text search and an
  ordered B+tree.
- **Multimodal.** Content-addressed blob store (SHA-256, dedup + refcount) and
  local embeddings.
- **Secure by default where it counts.** Optional **XChaCha20-Poly1305**
  encryption at rest (WAL and blobs, Argon2id key derivation); `unsafe` is
  confined to the C-ABI crate and budgeted in `unsafe-allowlist.toml`.
- **Interoperable.** A stable C-ABI (`ruscadb-ffi`) with thin Python (ctypes) and
  Node (koffi) wrappers.

## Quick start

Add the facade crate to your project with a single command:

```bash
cargo add ruscadb --git https://github.com/MauricioFCC/RuscaDB
```

Or install the `ruscadb` executable (CLI + MCP server) for your platform:

```bash
# Linux / macOS
curl -fsSL https://raw.githubusercontent.com/MauricioFCC/RuscaDB/main/scripts/install.sh | sh
```

```powershell
# Windows (PowerShell)
powershell -ExecutionPolicy Bypass -File scripts/install.ps1
```

```bash
# or from source
cargo install --git https://github.com/MauricioFCC/RuscaDB --package ruscadb-cli --locked
```

> **No release published yet.** `releases/latest` returns 404, so the binary
> installers above fail until a `v*` tag is published. Use the source fallback
> and validate target/URL without installing:
> `cargo install --git https://github.com/MauricioFCC/RuscaDB --package ruscadb-cli --locked --dry-run`.

Full matrix of targets, MCP client configuration and language bindings:
[`docs/instalacion.md`](docs/instalacion.md). Documentation map:
[`docs/README.md`](docs/README.md).

Add the facade crate to your project (path/git for now; not yet published):

```toml
[dependencies]
ruscadb = { git = "https://github.com/MauricioFCC/RuscaDB", package = "ruscadb" }
```

```rust
use ruscadb::{ColumnDef, ColumnType, Database, DbConfig, ScalarMap, ScalarValue};

fn main() -> Result<(), ruscadb::RuscaError> {
    // Open (or create) a database: a data file plus a derived WAL + manifest.
    let mut db = Database::open(DbConfig::new("app.db", 256))?;

    // Declare a table and insert a row (insert auto-commits).
    db.create_table(
        "docs",
        vec![
            ColumnDef { name: "title".into(), col_type: ColumnType::Text },
            ColumnDef { name: "score".into(), col_type: ColumnType::Float },
        ],
    )?;
    db.insert(
        "docs",
        ScalarMap::from([
            ("title".to_string(), ScalarValue::Text("the quick brown fox".into())),
            ("score".to_string(), ScalarValue::Float(0.9)),
        ]),
    )?;

    // Query with RQL.
    let rows = db.execute("SELECT title FROM docs WHERE MATCH(title, 'fox')")?;
    println!("{rows:?}");
    Ok(())
}
```

Vectors, graphs and full-text are queried through the same language:

```rust
// k-nearest neighbours over a record's `embedding` field
db.execute("SELECT * FROM items KNN embedding <|5|> [0.1, 0.2, 0.3]")?;
// graph traversal from a seed node
db.execute("SELECT * FROM nodes TRAVERSE edges DEPTH 2")?;
// inspect the query plan
db.execute("EXPLAIN SELECT * FROM docs WHERE score > 0.5")?;
```

## Query language (RQL)

A small, typed, hand-written SQL dialect — no external parser. A DataFusion
`TableProvider` spike (parity + differential) exists behind an optional,
off-by-default `datafusion` feature (SPEC-0060 / ADR-013); the default runtime
stays free of it:

```sql
SELECT * FROM docs                                  -- projection + scan
SELECT a, b FROM t WHERE a > 1 AND b = 'x' LIMIT 10 -- filter + projection + limit
SELECT * FROM t ORDER BY score DESC LIMIT 10        -- ordering + limit
SELECT a, COUNT(*) FROM t GROUP BY a                -- group by + aggregates
SELECT * FROM t WHERE doc -> 'meta.tag' = 'ai'      -- document extraction
SELECT * FROM t WHERE doc @> '{"tags":["ai"]}'      -- document containment
SELECT * FROM t WHERE MATCH(title, 'fox')           -- full-text (BM25)
SELECT * FROM t KNN embedding <|5|> [0.1, 0.2, 0.3] -- ANN vector search
SELECT * FROM t TRAVERSE edges DEPTH 3              -- graph traversal
EXPLAIN SELECT * FROM t WHERE a = 1                 -- plan inspection
INSERT INTO t (a, b) VALUES (1, 'x'), (2, 'y')      -- DML: affected rows
UPDATE t SET b = 'z' WHERE a = 1                    -- DML: update
DELETE FROM t WHERE a = 2                           -- DML: logical delete
```

The IR, parser and grammar live in `ruscadb-query`; the executor lives in the
facade and filters by MVCC snapshot visibility.

## Workspace

| Crate | Role |
|---|---|
| `ruscadb-core` | Domain: `Record`, `ScalarValue`, `RuscaError`, ports. |
| `ruscadb-storage` | LRU-K buffer pool + paged file. |
| `ruscadb-wal` | Global WAL (CRC32C, recovery, encryption). |
| `ruscadb-query` | RQL lexer, parser and IR. |
| `ruscadb-vector` | HNSW index. |
| `ruscadb-fvs` | Hybrid filtered vector search (pre/in/post). |
| `ruscadb-graph` | CSR adjacency + traversal. |
| `ruscadb-fts` | Inverted index + BM25. |
| `ruscadb-btree` | Ordered B+tree. |
| `ruscadb-txn` | MVCC snapshot isolation + versioned manifest. |
| `ruscadb-ts` | Time-series: bucketing, windows, resampling. |
| `ruscadb-multimodal` | Content-addressed blob store. |
| `ruscadb-ai` | Local embeddings. |
| `ruscadb-crypto` | XChaCha20-Poly1305 + Argon2id. |
| `ruscadb-ffi` | Stable C-ABI. |
| `ruscadb-py` / `ruscadb-node` | Python / Node bindings (thin wrappers in `bindings/`). |
| `ruscadb-wasm` | WebAssembly (browser) bindings. |
| `ruscadb-mcp` | MCP server over stdio (tools + resources). |
| `ruscadb-cli` | Executable `ruscadb`: RQL shell, DDL and MCP stdio server. |
| `ruscadb` | **Facade / composition root** (wires everything; `Database`). |
| `ruscadb-testkit` | Test utilities and oracles. |
| `xtask` | Developer tasks (`cargo xtask trace`). |

## Architecture

Hexagonal (ports & adapters). **Dependency arrows always point toward
`ruscadb-core`**; an adapter never depends on another adapter — composition lives
in the `ruscadb` facade. The guard `cargo xtask check-architecture` enforces
0 cycles and 0 forbidden edges.

```mermaid
flowchart TB
    Clients["Applications · Python · Node · C · WASM · MCP"] --> DB["<b>ruscadb</b> — facade / composition root (Database)"]
    DB --> Query["query — RQL lexer, parser & IR"]
    DB --> Txn["txn — MVCC snapshot isolation + manifest"]
    DB --> Wal["wal — CRC32C frames, recovery, encryption"]
    DB --> Storage["storage — LRU-K buffer pool + paged file"]
    DB --> Indexes["vector · fvs · graph · fts · btree · ts · multimodal · ai · crypto"]
    Query --> Core["<b>ruscadb-core</b> — domain: Record, ScalarValue, RuscaError, ports"]
    Txn --> Core
    Wal --> Core
    Storage --> Core
    Indexes --> Core
    classDef amber fill:#FFF7E6,stroke:#F59E0B,color:#1F2328
    classDef core fill:#F59E0B,stroke:#B45309,color:#FFFFFF
    class Clients,DB,Query,Txn,Wal,Storage,Indexes amber
    class Core core
```

## Security

- Optional encryption at rest (AEAD XChaCha20-Poly1305; Argon2id KDF) for the
  WAL and the blob store; see [`specs/encrypted_at_rest.md`](specs/encrypted_at_rest.md).
- `unsafe` is only allowed in `ruscadb-ffi` and the minimal WASI ABI
  (`ruscadb-wasm-wasi`), with a per-crate budget and a `// SAFETY:`
  justification on every block. Every other crate is
  `#![forbid(unsafe_code)]`.
- Supply chain: `cargo-deny`, `cargo-audit`, CycloneDX SBOM and gitleaks.
- Operations runbook (open/lock, schema migrations, backup & restore, key
  rotation, troubleshooting): [`docs/operacion.md`](docs/operacion.md).
- Report vulnerabilities per [`SECURITY.md`](SECURITY.md) — please do **not** open
  a public issue for security reports.

## Development

Methodology: **spec-first (SDD/SDAD) + adversarial TDD + mutation testing**. Every
feature has a `specs/<feature>.md` with acceptance criteria, and every AC maps to
a `test_ac_XXXX_NN_*` test enforced by `cargo xtask trace`.

Gate **T1** (must be green before commit):

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
cargo xtask check-architecture
cargo xtask check-unsafe
python scripts/check_ci_config.py
cargo xtask trace
```

Mutation score ≥ 70% for merge, ≥ 85% nightly (see `.github/workflows/nightly.yml`).
When several agents build in parallel, isolate the Cargo target directory to avoid
stale-artifact contamination — see `.opencode/config/rust-isolation.md` and
`scripts/isolated-cargo.ps1`.

See [`CONTRIBUTING.md`](CONTRIBUTING.md) for the full workflow.

## Frontier capabilities (feature flags)

Las capacidades puras de Rust están **activadas por defecto** (zero deps externas).
Las que requieren dependencias externas quedan **off por defecto**:

| Feature | Dep externa | Descripción |
|---|---|---|
| `zstd-compression` | `zstd` | Compresión zstd real para WAL |
| `arrow-columnar` | `arrow` | Engine columnar Arrow |
| `pgwire-real` | `pgwire` | PostgreSQL wire protocol real |
| `metrics` | `metrics` | Métricas de latencia de commit |

Capacidades puras (activadas por defecto, sin deps externas): `columnar`, `geo`,
`compression`, `fts-advanced`, `ts-advanced`, `observability`, `backup`,
`ts-retention`, `fts-scoring`, `incremental-backup`, `time-travel`, `spatial`,
`ivf-pq`, `onnx`, `pgwire`.

RuscaDB ships optional capabilities behind feature flags. Enable with `--features`:

| Feature | Spec | Description |
| --- | --- | --- |
| `columnar` | SPEC-0110 | Columnar engine: in-memory + on-disk `RCOL1` (ALP/FOR + bit-packing) |
| `onnx` | SPEC-0111 | MLP inference in pure Rust (2-layer ReLU + softmax); `ort` runtime pending |
| `geo` | SPEC-0112 | Geospatial types (Point, Rect) with distance and containment |
| `pgwire` | SPEC-0113 | PostgreSQL wire v3 codec (big-endian, `handle_query`); TCP server pending |
| `spatial` | SPEC-0114 | R-tree spatial index (insert + range query) |
| `compression` | SPEC-0115 | RLE compression (compress/decompress) |
| `backup` | SPEC-0116 | Online backup (file copy) |
| `fts-advanced` | SPEC-0117 | Fuzzy matching (Levenshtein), phrase matching, stemming |
| `ts-advanced` | SPEC-0118 | Time-series downsampling (avg/max/min) |
| `observability` | SPEC-0119 / SPEC-0197 | Prometheus metrics registry + text export; optional HTTP scrape (`metrics-http`, `GET /metrics`) |
| `incremental-backup` | SPEC-0120 | Incremental backup (timestamp-based) |
| `metrics` | SPEC-0080 | Commit latency metrics |

Vector search can select its resolution strategy in RQL (SPEC-0181):
`KNN embedding <|k|> [v...] USING AUTO|QUANTIZED|FILTERED|EXACT`
(`ruscadb_search_quantized` / `ruscadb_search_filtered` in the C ABI).

### Concurrent readers (SPEC-0109)

```rust
// Open in read-only mode (no exclusive lock, multiple readers)
let reader = Database::open_readonly(DbConfig::new("app.db", 64))?;
let rows = reader.execute("SELECT * FROM docs")?;
// Writes return RuscaError::ReadOnly
```

## License

Licensed under the Apache License, Version 2.0 — see [`LICENSE`](LICENSE).
