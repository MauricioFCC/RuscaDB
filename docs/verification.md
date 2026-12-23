# Verificación de RuscaDB — gates T1/T2/T3 y golden path

Este documento es el **golden path** de verificación (roadmap §7.1 y §6.5,
SPEC-0016). Describe qué valida cada tier, qué bloquea el merge y **cómo correr
cada gate localmente** antes de pushear.

Regla de oro: nada entra a `main` sin **T1 verde ∧ T2 verde ∧ spec trazada**.

```
T1  determinista   < 90 s    bloquea merge   .github/workflows/ci.yml
T2  LLM-judge      < 10 min  bloquea merge   local + revisión
T2m mutación-diff  variable  bloquea merge   ci.yml (job mutation-diff, solo PR)
T3  regression     < 60 min  alert-only      .github/workflows/nightly.yml
```

---

## T1 — determinista (bloquea merge, < 90 s)

Mismos comandos que ejecuta `.github/workflows/ci.yml` en cada push/PR a `main`.

```bash
# 1) Formato y lints
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings

# 2) Tests (unit + integración)
cargo test --workspace --all-features --locked

# 3) Guardrails de arquitectura y unsafe
cargo xtask check-architecture   # hexagonal: 0 ciclos, 0 aristas prohibidas
cargo xtask check-size      # ratchet de tamaño por fichero (solo baja)
cargo xtask check-unsafe    # política de unsafe y presupuestos
cargo xtask check-complexity # ratchet de complejidad por función (stdlib)
cargo xtask check-hygiene   # unwrap/expect/panic/todo/dbg fuera de cfg(test)
cargo xtask check-duplication # ratchet de bloques duplicados (ventana 12)
cargo xtask check-features  # FEATURES ↔ [features] de ruscadb
cargo xtask api-manifest --check api-baseline.json  # API pública vs baseline

# 4) Trazabilidad SDD (spec -> test)
cargo xtask check-specs   # frontmatter, ids unicos, status/maturity
cargo xtask trace
cargo xtask contract   # marcadores @spec y estados de specs (SPEC-0061)
cargo xtask audit      # ACs sin test, stubs y todo!/unimplemented!
# indice generado: cargo xtask gen-specs-index -> docs/specs-index.md

# 5) Config de CI/supply chain (SPEC-0016)
python scripts/check_ci_config.py

# 6) Supply chain
cargo deny check          # advisories + licenses + bans + sources (deny.toml)
cargo audit               # RustSec advisories
```

`--all-features` activa la feature opcional `datafusion` (spike `TableProvider`
de SPEC-0060, OFF por defecto, ADR-013): CI la compila una vez y la amortiza
con rust-cache; el árbol normal no la incluye (AC-0060-03).

Estado de referencia (actualizado 2026-12-23): **260 specs (259 implementadas + 1 propuesta), 883 AC trazados** (`cargo xtask trace`), **suite completa**
ejecutada en CI (`cargo test --workspace --all-features`).
Madurez por spec: `docs/specs-index.md` y `docs/RuscaDB-gap-register.md`.

Atajo opcional (mismos comandos, vía pre-commit):

```bash
pre-commit install
pre-commit run --all-files   # gitleaks + cargo fmt + cargo clippy
```

### Orientacion para agentes: `cargo xtask how`

`cargo xtask how [crate]` imprime el mapa de arquitectura generado desde
`architecture.toml` (crates y aristas declaradas), `specs/*.md`
(`boundaries.crates`), `size-baseline.txt` y `unsafe-allowlist.toml`. Por crate:
resumen, dependencias, consumidores, specs, "donde vive" y gotchas. Es de solo
lectura y **no es un gate**; sirve para orientarse antes de tocar codigo
(SPEC-0227). Una crate no declarada devuelve codigo de salida 2.

**Fitness functions** relevantes (roadmap §4.7): FF-01/FF-02 (grafo hexagonal),
FF-04 (`unsafe`), FF-08 (mutation score), FF-10 (dependencias), FF-11 (specs).

### Cross-platform (SPEC-0033/SPEC-0046) — T1

El job `test` de `ci.yml` corre sobre una **matriz OS rápida** en paralelo
(ubuntu + windows) para no bloquear el PR con la cola de runners de macOS:

```yaml
strategy:
  fail-fast: false
  matrix:
    os: [ubuntu-latest, windows-latest]
runs-on: ${{ matrix.os }}
```

Mismos comandos por runner (`cargo test --workspace --all-features --locked`);
el workspace debe ser portable (sin rutas de SO ni separadores hardcodeados).
`fail-fast: false` evita que un SO rojo cancele la evidencia del otro.
`scripts/check_ci_config.py` valida que la matriz declare ubuntu+windows.

**macOS se valida en T3** (`nightly.yml`, job `test-macos`) por `schedule`: la
cola de runners macOS es larga (~20 min) y no debe retrasar el feedback de
push/PR. Ver la sección T3.

### Higiene de release y MSRV (SPEC-0089/SPEC-0090) — T1

Dos jobs adicionales en `ci.yml`:

- **`commits`** (solo `pull_request`): corre `cargo xtask check-commits
  --range origin/<base>..HEAD` (Conventional Commits) y
  `cargo xtask check-changelog CHANGELOG.md` (sección `[Unreleased]`
  documentada). Falla ruidoso (exit 2) si no hay commits que revisar.
- **`msrv`**: compila con la toolchain del piso (`rust-version` = 1.89) y
  `cargo check --workspace --all-features --locked`, para que el MSRV no sea
  una promesa sin verificar. La versión vive en un solo lugar (`Cargo.toml`);
  `scripts/check_ci_config.py` compara el job contra ella.

El **release** lo publica `.github/workflows/release.yml` al empujar un tag
`v*` (SPEC-0089): valida la sección `[X.Y.Z]` del CHANGELOG, corre los guards,
genera el SBOM CycloneDX y crea el GitHub Release con las notas extraídas del
CHANGELOG. Mínimo privilegio: `contents: read` global, `contents: write` solo
en el job de publicación.

```bash
# Local: los mismos validadores que CI
cargo xtask check-commits --range origin/main..HEAD
cargo xtask check-changelog CHANGELOG.md --tag v0.1.0 --notes-out notas.md
python scripts/check_ci_config.py
```

### Escritura estructurada MCP (SPEC-0091) — T1

La fachada gana `Database::update(table, id, scalars)` (actualización parcial de
una fila viva por `RecordId`, reutilizando la ruta de índices del
`UPDATE ... WHERE`) y el servidor MCP publica las tools `update`/`delete` solo
con `McpServer::read_write`:

```bash
cargo test -p ruscadb --test row_update_api            # AC-0091-01
cargo test -p ruscadb --lib row_update                 # unit de la API
cargo test -p ruscadb-mcp --test mcp_write_tools_advanced  # AC-0091-02..04
```

Contrato: el adapter **no compone SQL** (identificadores/valores no inyectables);
el permiso real lo aplica el RBAC de la `Database` (rol `Read` ⇒ `-32000`) y un
`RecordId` inválido responde `-32602`. En solo lectura las tools responden un
rechazo accionable y no aparecen en `tools/list`.

### Reporte de cobertura de ramas (SPEC-0092) — T1

El job `coverage` publica un reporte explícito de ramas (BRDA) por crate
reutilizando el `lcov.info` del gate (sin re-ejecutar la suite):

```bash
python scripts/branch_coverage_report.py lcov.info \
  --scope ruscadb-core/ --min-branch 70 \
  --scope ruscadb-txn/ --min-branch 70 \
  --scope ruscadb-wal/ --min-branch 70 \
  --json-out branch-coverage.json
```

`scripts/check_ci_config.py` (`check_branch_report_job`) valida el cableado y
`crates/xtask/tests/branch_coverage.rs` cubre AC-0092-01/02.

### Persistencia del caché semántico (SPEC-0093) — T1

`Database::close` persiste el caché KNN en `<data>.cache.json` (versión 1,
`tmp`+`rename`) y `Database::open` lo restaura *best-effort*; una mutación
retira el sidecar y una base cifrada no persiste ni carga el caché en claro.

```bash
cargo test -p ruscadb --test semantic_cache_persistence   # AC-0093-01..04
```

### Gate RED-first (SPEC-0094) — T1 (solo PR)

Un spec en curso (`status: planned`/`draft`) tocado por el PR debe tener sus
tests citados por los ACs **en rojo**: `cargo xtask red <spec>` ejecuta
`cargo test --exact` (acotado a los crates del spec), clasifica la salida
(`Red`/`AlreadyPassing`/`Missing`) y el job `red-first` lo aplica a los specs
en curso del diff vía `scripts/red_first_gate.py --diff pr.diff`.

```bash
cargo test -p xtask --test red_first                 # AC-0094-02..04 (CLI/script/wiring)
cargo xtask red specs/<feature>.md                   # local: exige RED
python scripts/red_first_gate.py --list              # specs en curso
```

### Paginación RQL (SPEC-0096) — T1

`SELECT ... [ORDER BY ...] [LIMIT n] [OFFSET m]`: el `OFFSET` se aplica después
del `ORDER BY` y antes del `LIMIT` (incluido el implícito anti-DoS) en la ruta
de escaneo, la de agregación (`GROUP BY`) y el `JOIN`.

```bash
cargo test -p ruscadb --test query_pagination   # AC-0096-01/02
cargo test -p ruscadb-query                     # AC-0096-03 (parseo/Display)
cargo test -p ruscadb --test query_distinct     # AC-0097-01/02 (DISTINCT)
```

### Gate de mutación sobre el diff (SPEC-0098) — T2m

`scripts/mutation_diff_gate.py` puntúa los dos esquemas de `outcomes.json` de
cargo-mutants (dict legacy y cadena v25+) y falla ruidoso (exit 2) ante un
estado desconocido; `timeout` cuenta como matado.

```bash
cargo test -p xtask --test mutation_gate
cargo mutants --in-diff pr.diff --baseline=skip -o mutants.out
python scripts/mutation_diff_gate.py mutants.out/outcomes.json --min-score 70
```

### LLM del harness: dev local (llama.cpp) / prod OpenAI (SPEC-0100)

El T2 LLM-judge usa `scripts/llm_provider.py`, agnóstico de proveedor y
seleccionable por entorno:

```bash
# Dev (default): llama.cpp llama-server (OpenAI-compatible, sin API key)
RUSCADB_LLM_PROVIDER=local RUSCADB_LLM_BASE_URL=http://127.0.0.1:8080/v1 \
  python scripts/llm_provider.py --show-config
# Producción: OpenAI
RUSCADB_LLM_PROVIDER=openai OPENAI_API_KEY=sk-... \
  python scripts/llm_judge.py pr.diff
```

`local` (llama.cpp) es el default de desarrollo; `openai` es producción y exige
`OPENAI_API_KEY` (si falta, exit 2 accionable). `ollama` (11434) queda como
compatibilidad legacy. `--show-config`/`--show-prompt` no tocan la red.

---

## T2 — LLM-judge (bloquea merge, < 10 min)

Se ejecuta sobre el **diff del PR** antes del merge:

- **Spec Fidelity ≥ 0.90**: el cambio satisface su `specs/<feature>.md`.
- **Behavioural spec** (pre/post) y **adversarial review** (0 hallazgos HIGH).
- **Mutantes in-diff** (`MS_diff ≥ 70 %`):

```bash
# Genera el diff del PR y mide los mutantes que toca.
git diff origin/main...HEAD > pr.diff
cargo mutants --in-diff pr.diff --in-place --baseline=skip
```

- **Judge** `repeat:3`, `temperature=0`, mayoría ≥ 2/3 (ver SPEC del LLM-judge).

### T2m — mutación sobre el diff (bloquea merge, SPEC-0061)

Parte determinista y bloqueante de T2: el job `mutation-diff` de `ci.yml`
(solo `pull_request`) muta únicamente el diff contra la base y exige
`MS_diff >= 70 %` vía `scripts/mutation_diff_gate.py`:

```bash
git diff origin/main...HEAD > pr.diff
cargo mutants --in-diff pr.diff --in-place --baseline=skip -o mutants.out
python scripts/mutation_diff_gate.py mutants.out/outcomes.json --min-score 70
```

Sin mutantes puntuables en el diff (p. ej. solo docs) el gate pasa con nota;
bajo el umbral falla con el conteo (matados/totales). `check_ci_config.py`
valida el cableado del job. Puerta solo-PR: en push a `main` no hay base
contra la que medirse.

### Política de cobertura (bloquea merge, SPEC-0061 + SPEC-0079)

El job `coverage` de `ci.yml` corre la suite instrumentada con
`cargo llvm-cov` en ubuntu y aplica `scripts/coverage_gate.py` sobre el
`lcov.info` con un scope por familia de crates y su umbral propio:

```bash
cargo llvm-cov --workspace --all-features --locked --lcov --output-path lcov.info
python scripts/coverage_gate.py lcov.info \
  --scope ruscadb-core/ --min-line 80  --min-branch 70 \
  --scope ruscadb-txn/  --min-line 90  --min-branch 70 \
  --scope ruscadb-wal/  --min-line 90  --min-branch 70
```

Medición de referencia (2026-10-13, artefacto `coverage-lcov` del run verde
`edb4d77`): core 96.4 %, `ruscadb-txn/` 96.5 %, `ruscadb-wal/` 96.6 %,
`ruscadb-query/` 93.8 %, `ruscadb-vector/` 94.7 %, `ruscadb-fvs/` 99.2 %,
`ruscadb-fts/` 99.8 % (línea; rama n/a: el export lcov no lleva BRDA, se
activa añadiendo `--branch-coverage` a `cargo llvm-cov`).

Medición local Windows (2026-11-03, rustup 1.99.0 + `llvm-tools-preview`,
scopes core/txn/wal + tests del facade):

```text
cargo llvm-cov --no-clean -p ruscadb -p ruscadb-core -p ruscadb-txn -p ruscadb-wal \
  --all-features --locked --lcov --output-path lcov.info
core 84.9 % · txn 97.0 % · wal 94.0 % · gate PASS (BRDA n/a)
```

Nota: `--no-clean` es necesario si se precompilan los ejemplos en el target de
cobertura; `cargo llvm-cov` sin él limpia artefactos y `examples_smoke` falla
por binarios ausentes.

Semántica del gate (contrato SPEC-0061, conservado por SPEC-0079): la salida
imprime el % de línea/rama **por crate** dentro de cada scope para ver qué
crate arrastra el número; exit `0` = todos los scopes cumplen, exit `1` =
algún scope bajo umbral (nombra al infractor), exit `2` = scope sin datos o
lcov vacío: fallo ruidoso, nunca verde silencioso. Umbrales: core es el SLO
del roadmap (80/70); txn/wal son *hard floors* a 90 con ~6 pts de holgura
sobre lo medido — un descenso real de cobertura los rompe, ruido legítimo no.

### Gates estadísticos SLO (bloquea merge en PR, SPEC-0082)

Los runners de GitHub tienen CV ≈ 2.7 %, así que gatear «latencia ≤
baseline × 1.10» o «recall ≥ 0.93» con umbrales fijos produce falsos
positivos. `scripts/slo_gate.py` (solo stdlib, sin red) sustituye umbrales
por **tests de hipótesis** con contrato de salida 0/1/2 (SPEC-0079):

| Modo | Test estadístico | Uso |
| --- | --- | --- |
| `mann-whitney` | U unilateral con continuidad y empates, **p < 0.002** (Bonferroni ≈ 25 métricas) | latencias independientes |
| `bootstrap` | 10 000 remuestreos pareados, semilla fija, CI 99.8 % | recall@10 sobre los mismos pares de consulta |
| `aa` | Mann-Whitney entre dos muestras de la misma build | calibración del noise floor (cero falsos positivos) |

Cómo correrlo local:

```bash
python scripts/slo_gate.py benches/baselines/slo/latency_same.json      # => 0
python scripts/slo_gate.py benches/baselines/slo/latency_regression.json # => 1
python scripts/slo_gate.py benches/baselines/slo/malformed.json          # => 2
# Dos corridas de criterion (misma máquina), test z de Welch direccional:
cargo bench -p ruscadb-wal --bench wal_commit -- --sample-size 10
cp -r target/criterion criterion_base   # (tras la corrida base)
python scripts/slo_gate.py --criterion-pair criterion_base criterion_head --n 10
```

En CI, el workflow `.github/workflows/slo.yml` corre en cada PR: primero el
smoke de los fixtures versionados (segundos) y después dos corridas de
criterion — **base del PR y HEAD en el mismo runner** (comparación
intra-máquina, sin ruido entre máquinas) — y aplica
`--criterion-pair`. Exit `1` nombra el bench o la métrica infractor; exit `2`
es entrada malformada o baseline ausente: fallo ruidoso, nunca verde
silencioso. La suite `crates/ruscadb/tests/slo_gates.rs` asienta los tres
AC con los fixtures.

---

## T3 — regression nightly (alert-only, < 60 min)

Corre en `.github/workflows/nightly.yml` (`schedule` diario + `workflow_dispatch`).
**No bloquea PRs**: todos los jobs son `continue-on-error: true` y suben
artifacts. Un fallo T3 abre un issue *blocking* (roadmap §7.1).

### Mutation full sharded (MS documentado ≥ 85 %, FF-08)

```bash
# Shard local k de N (N=8 en CI); repetir k=0..N-1 o usar la matriz del workflow.
cargo mutants --workspace --shard=0/8 --in-place
# Reporte: mutants.out/outcomes.json  (artifact mutants-outcomes-<shard>)
```

Umbral T3: **mutation score ≥ 85 %** (merge T2: ≥ 70 %). Alert-only.

### Fuzzing continuo (libFuzzer, nightly)

```bash
rustup toolchain install nightly
cargo install cargo-fuzz

cd fuzz
cargo +nightly fuzz run query_parse  -- -max_total_time=300
cargo +nightly fuzz run wal_recover  -- -max_total_time=300
```

Invariantes (roadmap §6.2): `query_parse` y `wal_recover` nunca entran en pánico
ante entradas arbitrarias. Exit criteria: fuzz sin crash 7 días (§6.5).

### Miri — UB/`unsafe` en crates sin `unsafe`

```bash
rustup toolchain install nightly --component miri
cargo +nightly miri setup
cargo +nightly miri test -p ruscadb-query -p ruscadb-fts -p ruscadb-core
```

### Sanitizers — AddressSanitizer (SPEC-0033)

Detecta errores de memoria (use-after-free, buffer overflow) en `ruscadb-ffi`,
el único crate con `unsafe` permitido. Corre en nightly con `rust-src`:

```bash
rustup toolchain install nightly --component rust-src
RUSTFLAGS="-Zsanitizer=address" ASAN_OPTIONS=detect_leaks=0 \
  cargo +nightly test -p ruscadb-ffi --target x86_64-unknown-linux-gnu
```

`ASAN_OPTIONS=detect_leaks=0` porque el allocator de Rust no es leak-clean por
diseño; interesan los errores de memoria. El job `sanitizers` es **alert-only**
(`continue-on-error: true`) y sube `asan-test.log` como artifact.

### Loom — model checking del MVCC (SPEC-0053)

El job `loom` de nightly explora planificaciones de commits/snapshots
concurrentes con `RUSTFLAGS="--cfg loom"` (sin toolchain nightly):

```bash
RUSTFLAGS="--cfg loom" cargo test -p ruscadb-txn --test loom_mvcc
```

Alert-only (`continue-on-error: true`). Sin el flag, loom ejecuta cada modelo
una sola vez (sigue verde); con el flag explora las planificaciones acotadas
(`preemption_bound`).

### macOS — cross-platform fuera del PR (SPEC-0046)

La cobertura macOS se movió fuera del PR: el job `test-macos` de `nightly.yml`
corre en `macos-latest` con `continue-on-error: true` (alert-only):

```bash
cargo test --workspace --all-features --locked
```

Se ejecuta en `schedule`/`workflow_dispatch` porque la cola de runners macOS es
larga. `scripts/check_ci_config.py` valida que nightly declare un job en
`macos-latest` y que `ci.yml` mantenga la matriz rápida ubuntu+windows.

### Benches — criterion smoke P95 (SPEC-0059)

El job `benches` de nightly compila y corre los benches criterion en modo
smoke (`-- --test`: una pasada por bench, sin medición estadística), el
equivalente al AC-0059-01:

```bash
# Comando real del job `benches` de nightly.yml (ejecuta el AC como test #[ignore]):
cargo test -p ruscadb --test bench_smoke -- --ignored --exact test_ac_0059_01_benches_compile_and_run

# Smoke local (< 5 min, NF-0059-01) — misma cobertura que el AC:
cargo bench -p ruscadb --bench facade_smoke \
  -p ruscadb-wal --bench wal_commit \
  -p ruscadb-vector --bench knn_latency -- --test

# Medición real con baseline (comparación entre ramas):
cargo bench --workspace --benches -- --save-baseline main
cargo bench --workspace --benches -- --baseline main
```

Los benches viven en `crates/{ruscadb,ruscadb-wal,ruscadb-vector}/benches/`
(point-read indexado + ingest blob 1 MiB, group-commit WAL c=64, latencia
HNSW k=10). La baseline versionada inicial está en
`benches/baselines/initial.md` (tablas p50/p95 + receta `critcmp`). El gate
P95 ≤ +5 % alert-only se valida comparando contra esa baseline; el job CI es
`continue-on-error: true` y el AC vive como test `#[ignore]` en
`crates/ruscadb/tests/bench_smoke.rs` para no penalizar el T1.

### SBOM (CycloneDX, supply chain §6.5)

Job `sbom` de T1 (informativo): `cargo cyclonedx --format json --all`.

---

## Nota: toolchain de cargo-mutants

`.cargo/mutants.toml` **no** admite una clave `toolchain` (cargo-mutants usa
`deny_unknown_fields`). El pin de reproducibilidad vive en `rust-toolchain.toml`
(canal estable 1.97.1) y la selección explícita se hace en la **invocación**
(`cargo +<toolchain> mutants`). `scripts/check_ci_config.py` y el test
`test_ac_0016_02_mutants_config_is_valid` verifican esta política para no romper
el parseo de T1/T2/T3.

---

## Cómo se valida esta configuración

| Artefacto | Gate | Comando |
|---|---|---|
| `ci.yml` (matriz rápida) | SPEC-0033/SPEC-0046/AC-01 | `python scripts/check_ci_config.py`, `cargo test -p xtask` |
| `nightly.yml` (`test-macos`) | SPEC-0046/AC-02 | idem |
| `ci.yml` (`mutation-diff`) | SPEC-0061/T2m | `scripts/mutation_diff_gate.py` (MS_diff ≥ 70 %) |
| `ci.yml` (`coverage`) | SPEC-0061 | `scripts/coverage_gate.py` (core ≥ 80/70) |
| `ci.yml` (`commits`) | SPEC-0089/AC-03 | `cargo xtask check-commits` + `cargo xtask check-changelog` |
| `release.yml` (tags `v*`) | SPEC-0089/AC-03 | `cargo xtask check-changelog --tag` + SBOM |
| `ci.yml` (`msrv`) | SPEC-0090/AC-01 | `scripts/check_ci_config.py` (`rust-version`) |
| `ruscadb` (`Database::update`) | SPEC-0091/AC-01 | `cargo test -p ruscadb --test row_update_api` |
| `ruscadb-mcp` (`update`/`delete`) | SPEC-0091/AC-02..04 | `cargo test -p ruscadb-mcp --test mcp_write_tools_advanced` |
| `ci.yml` (`coverage`, BRDA) | SPEC-0092/AC-02 | `scripts/branch_coverage_report.py` + `check_ci_config.py` |
| `ruscadb` (`<data>.cache.json`) | SPEC-0093/AC-01..04 | `cargo test -p ruscadb --test semantic_cache_persistence` |
| `ci.yml` (`red-first`) | SPEC-0094/AC-02 | `cargo xtask red` + `scripts/red_first_gate.py` |
| `docs/MVP.md` | SPEC-0095/AC-01..02 | `cargo test -p ruscadb --test mvp_doc_coherence` |
| RQL (`LIMIT/OFFSET`) | SPEC-0096/AC-01..03 | `cargo test -p ruscadb --test query_pagination` + `cargo test -p ruscadb-query` |
| RQL (`SELECT DISTINCT`) | SPEC-0097/AC-01..03 | `cargo test -p ruscadb --test query_distinct` + `cargo test -p ruscadb-query` |
| RQL (`LEFT JOIN`) | SPEC-0099/AC-01..03 | `cargo test -p ruscadb --test join_left` + `cargo test -p ruscadb-query` |
| LLM provider (T2 judge) | SPEC-0100/AC-01..05 | `cargo test -p xtask --test llm_provider` (offline) |
| Índices derivados (`reap`) | SPEC-0101/AC-01..04 | `cargo test -p ruscadb --test derived_index_compaction` |
| RQL (`RETURNING`) | SPEC-0102/AC-01..03 | `cargo test -p ruscadb --test dml_returning` |
| RQL (`RIGHT`/`FULL`/`CROSS`) | SPEC-0103/AC-01..04 | `cargo test -p ruscadb --test join_outer` |
| Índices secundarios (multi) | SPEC-0104/AC-01..08 | `cargo test -p ruscadb --test multi_index` (AC-01..04) + `cargo test -p ruscadb --lib catalog` (AC-05..08) |
| Pool cifrado (overlay WAL) | SPEC-0106/AC-01..07 | `cargo test -p ruscadb --test encrypted_pool` (AC-01/02/05/06) + `cargo test -p ruscadb --lib database` (AC-03/04/07) |
| RQL (`UPSERT`) | SPEC-0107/AC-01..09 | `cargo test -p ruscadb --test query_upsert` + `cargo test -p ruscadb-query` |
| `mutation_diff_gate.py` | SPEC-0098/AC-01..03 | `cargo test -p xtask --test mutation_gate` |
| `nightly.yml` (`benches`) | SPEC-0059 | `bench_smoke` (AC-0059-01, `#[ignore]`) |
| `nightly.yml` (`loom`) | SPEC-0053 | `RUSTFLAGS="--cfg loom"` |
| `xtask contract` | SPEC-0061 | `cargo xtask contract` (marcadores + estados) |
| `check_ci_config.py` (runners) | SPEC-0046/AC-03 | idem |
| `nightly.yml` (sanitizers) | SPEC-0033/AC-02 | idem |
| `nightly.yml` | SPEC-0016/AC-01 | idem |
| `.cargo/mutants.toml` | SPEC-0016/AC-02 | idem |
| `deny.toml` | SPEC-0016/AC-03 | idem |
| `.pre-commit-config.yaml` | §6.5 | `pre-commit run --all-files` |

---

## Última verificación de referencia (actualizada 2026-12-10)

```text
cargo test --workspace --all-features -j 2   241 suites, 1358 tests, 0 fallos, 1 ignorado
cargo clippy --workspace --all-targets --all-features -- -D warnings   OK
cargo fmt --all -- --check                    OK
cargo xtask audit                             0 ACs sin test, 0 todo!/unimplemented!
cargo xtask check-specs                       258 specs (258 impl, 0 proposed, 0 accepted)
cargo xtask trace                             878 AC
cargo test -p ruscadb --test cursor           3/3 AC-0217 verdes
cargo test -p ruscadb-vector                  20/20 (4 AC-0216 verdes)
cargo test -p ruscadb-wasm --features engine   4/4 AC-0215 verdes
cargo test -p ruscadb --test join_spill        4/4 AC-0218 verdes
cargo test -p ruscadb --test flight --features arrow-flight  4/4 AC-0219 verdes
cargo test -p ruscadb --test adapters --features pgwire-tcp,otel-http,kms  5/5 AC-0220 verdes
cargo test -p ruscadb-crypto --test pqc_audit  3/3 AC-0221 verdes
cargo test -p ruscadb --test cursor_phase2  3/3 AC-0222 verdes
cargo test -p ruscadb --test join_spill_outer  3/3 AC-0223 verdes
cargo test -p ruscadb --test adapters --features pgwire-tcp,pgwire-tls  2/2 AC-0224 verdes
cargo test -p ruscadb --test cast_concat  3/3 AC-0225 verdes
cargo test -p ruscadb --test stream_order  3/3 AC-0226 verdes
cargo check -p ruscadb-wasm --target wasm32-wasip1 --features engine   OK
node --no-warnings scripts/wasi_smoke.mjs ...  WASI_PREPARED_ROWS=1
cd bindings/browser && npm test              BROWSER_SHIM_PREPARED_ROWS=1 + IDB reload
browser integrado (demo servida)             SELECT preparado row_count=1 y persiste tras reload
cargo xtask contract                          OK
cargo xtask check-architecture / check-unsafe OK
python scripts/check_ci_config.py             OK (incluye conformance ubuntu+windows)
python scripts/check_docs.py                  OK (52 ficheros, 76 enlaces)
python scripts/check_release_assets.py --dry-run     OK (8 targets/assets)
python scripts/check_release_checklist.py --dry-run  OK (checklist completa)
Release v0.1.0                              18 assets, checksums 0 bad, SBOM 213, smoke 0.1.0
python scripts/check_disk.py --min-free-gb 10  OK (preflight de espacio en target/)
python scripts/coverage_gate.py lcov.info ...  PASS (core 84.9, txn 97.0, wal 94.0)
cargo xtask mutation-score (parcial)          85,71 % (objetivo nightly >= 85 %)
```

Suite completa ejecutada en Windows/MSVC con `-j 2`; los tests de crash/VM
(`crash_tests`) quedaron verdes. El gate de mutación completo sigue siendo
responsabilidad del nightly (`mutation-score`).

Los conteos de specs/ACs y de `check_docs` son de la re-ejecución del
2026-12-15; la suite completa (241/1358) es el último run completo local. En
esta máquina (16 GB) el run completo de `--all-features` no es reproducible:
límite y evidencia en `docs/research/frontier-2026-12-09-poteto-methods.md`.
CI ejecuta la suite completa en cada push.

## Cierre SPEC-0261 — matriz de features y fallbacks (2026-12-23)

Verificación ejecutada en el worktree `feat/heavy-gaps` (Windows/MSVC):

```text
cargo fmt --all -- --check                            OK
cargo check -p ruscadb --no-default-features          OK (0 warnings)
cargo check -p ruscadb --no-default-features --features <f>
                                                      77/77 OK (0 warnings)
cargo check -p ruscadb --all-features --all-targets   OK
cargo clippy -p ruscadb --all-targets -- -D warnings  OK
cargo clippy -p ruscadb --no-default-features --lib   OK
cargo clippy -p ruscadb --all-features --all-targets  OK
cargo clippy --workspace --all-targets --all-features -- -D warnings  OK
cargo test -p ruscadb --lib                           379 passed, 0 failed
cargo test -p ruscadb --test feature_matrix           3/3 AC-0261 (default)
cargo test -p ruscadb --test feature_matrix --no-default-features  3/3 AC-0261
cargo test -p ruscadb --test spec_0187_operability    4/4 AC-0187 (default)
cargo test -p ruscadb --test spec_0187_operability --no-default-features  3/3
cargo test -p ruscadb --test adapters --features pgwire-tcp,otel-http,kms  6/6
cargo test -p ruscadb --test ts_facade                6/6
cargo test -p ruscadb --test materialized_views       4/4
cargo test -p ruscadb --test query_cache_db           2/2
cargo test -p ruscadb --test operational_hardening    5/5
cargo test -p ruscadb --test vector_knn_modes         5/5
cargo test -p ruscadb --test prepared                 1/1
cargo test -p ruscadb --test otel_real                4/4
cargo test -p ruscadb --test spatial                  2/2
cargo xtask check-specs                              256 specs (256 implemented, 256 real)
cargo xtask trace                                    870 AC trazados
cargo xtask contract                                 OK
cargo xtask audit                                    0 ACs sin test, 0 todo!/unimplemented!
cargo xtask check-changelog                          OK
cargo xtask check-architecture                       25 crates, 0 ciclos, 0 aristas prohibidas
cargo xtask check-size                               21 ficheros dentro de presupuesto
cargo xtask check-unsafe                             0 usos sobre presupuesto
python scripts/check_docs.py                         54 ficheros, 76 enlaces, 0 incidencias
python scripts/check_ci_config.py                    OK
```

No se re-ejecutó `cargo test --workspace --all-features` completo en este
cierre (el clippy workspace con `--all-features` sí quedó verde y la lib de
`ruscadb` + tests de integración afectados pasaron); la suite completa sigue
en CI. Detalle de la decisión en
`docs/research/frontier-2026-12-23-feature-matrix-fallbacks.md` y
`docs/adr/ADR-0261-feature-matrix-fallbacks.md`.

## Cierre SPEC-0262 — xtask guardián: complejidad, higiene y features (2026-12-23)

Verificación ejecutada en el worktree `feat/heavy-gaps` (Windows/MSVC):

```text
cargo fmt --all -- --check                            OK
cargo clippy --workspace --all-targets --all-features -- -D warnings  OK
cargo check -p ruscadb --no-default-features          OK
cargo test -p xtask                                  64 unit + 36 integration, 0 fallos
cargo test -p ruscadb-ffi                            1 passed, 0 failed
cargo xtask check-complexity                         157 funciones sobre umbral en presupuesto
cargo xtask check-hygiene                            0 marcadores en 222 ficheros de produccion
cargo xtask check-features                           77 features; FEATURES/default/implicaciones OK
cargo xtask check-size                               21 ficheros dentro de presupuesto
cargo xtask check-architecture                       25 crates, 0 ciclos, 0 aristas prohibidas
cargo xtask check-unsafe                             0 usos sobre presupuesto
cargo xtask check-specs                              257 specs (257 implemented, 257 real)
cargo xtask trace                                    875 AC trazados
cargo xtask contract                                 OK
cargo xtask audit                                    0 ACs sin test, 0 todo!/unimplemented!
cargo xtask check-changelog                          OK
python scripts/check_docs.py                         55 ficheros, 76 enlaces, 0 incidencias
python scripts/check_ci_config.py                    OK
python scripts/check_release_checklist.py --dry-run  OK
```

Latencia medida del binario `xtask` ya compilado (Windows/MSVC, proceso
completo incluyendo arranque): `check-complexity` ~1.22 s, `check-hygiene`
~0.77 s, `check-features` ~0.02 s. No se re-ejecutó la suite completa del
workspace en este cierre; `cargo clippy --workspace --all-targets
--all-features -D warnings` sí quedó verde. Detalle y alternativas descartadas
en `docs/research/frontier-2026-12-23-xtask-quality-ratchets.md` y
`specs/xtask_quality_ratchets.md`.

## Cierre SPEC-0263 — seguimiento del guardián xtask (2026-12-23)

Verificación ejecutada en el worktree `feat/heavy-gaps` (Windows/MSVC):

```text
cargo fmt --all -- --check                              OK
cargo clippy --workspace --all-targets --all-features -- -D warnings  OK
cargo test -p xtask                                    66 unit + 37 integration, 0 fallos
cargo test -p ruscadb --lib                          379 passed, 0 failed (53.7s)
cargo test -p ruscadb-ffi -- --test-threads=1        25 passed, 0 failed (single-thread)
cargo test -p ruscadb --test <11 targets dml/join/prepared/ts/executor>  OK
cargo xtask check-complexity                           128 funciones sobre umbral (157 -> 128)
cargo xtask check-duplication                          0 pares duplicados (3 -> 0)
cargo xtask check-hygiene                              0 marcadores en 223 ficheros
cargo xtask check-features                             77 features coherentes
cargo xtask api-manifest --check api-baseline.json     API compatible con baseline
cargo xtask check-size                                 21 ficheros dentro de presupuesto
cargo xtask check-architecture                         25 crates, 0 ciclos, 0 aristas prohibidas
cargo xtask check-unsafe                               0 usos sobre presupuesto
cargo xtask check-specs                                258 specs (258 implemented, 258 real)
cargo xtask trace                                      878 AC trazados
cargo xtask contract                                   OK
cargo xtask audit                                      0 ACs sin test, 0 todo!/unimplemented!
cargo xtask check-changelog                            OK
python scripts/check_docs.py                           57 ficheros, 76 enlaces, 0 incidencias
python scripts/check_ci_config.py                      OK
python scripts/check_release_checklist.py --dry-run    OK
```

Mutación (`cargo mutants`, `--in-place` con `cargo clean -p xtask` antes y
después):

- `hygiene.rs`: 1 mutante, **1 caught** (9 s).
- `duplication.rs` shard `1/8`: **19 mutantes, 13 caught, 5 missed, 1 unviable**
  (13/18 = **72.2 %** del shard; exit 2 por los 5 missed). Los 5 missed son
  condiciones de borde de normalización (`len < 6`, `||`, `is_trivial -> false`)
  que los tests actuales no fijan; el resto de mutantes (676 en total contando
  los 5 modulos nuevos de xtask) queda para shards/nightly.
- Un intento no-in-place de `hygiene.rs` hizo timeout tras 140 s de build
  frio + 30 s de test; por coste local se acoto la evidencia a in-place.

Suite completa `cargo test --workspace --all-features --locked`: **no
completada localmente**. Se intento 3 veces (directa, en background y via
`--no-run`); el entorno reinicio el servidor/cancelo el job durante el enlace
de los targets all-features (datafusion + tests de integracion), tal como ya
documenta `docs/research/frontier-2026-12-09-poteto-methods.md` para 16 GB;
la evidencia de ejecucion completa queda en CI. Los tests de los modulos
afectados (`-p xtask`, 66+37) y `cargo clippy --workspace --all-targets
--all-features -- -D warnings` si quedaron verdes.

Decisiones de alcance aplicadas: `coverage_gate.py` y
`branch_coverage_report.py` ya estan cableados y bloqueando en el job
`coverage` de `ci.yml` (probados en `crates/xtask/tests/`), y `cargo-deny` /
`cargo-audit` en el job `security`; no se duplican en xtask. `cargo-machete` /
`udeps` quedan fuera por requerir herramienta externa/nightly. Detalle en
`specs/xtask_guardian_followups.md`.
