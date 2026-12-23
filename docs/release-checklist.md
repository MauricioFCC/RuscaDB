# Checklist de release de RuscaDB

> Gate determinista y offline: `python scripts/check_release_checklist.py --dry-run`.
> Los pasos operativos (tag/push/publicación) requieren permisos y no los
> ejecuta el script. Estado de assets: `python scripts/check_release_assets.py --dry-run`.

## 1. Versión y changelog

- [ ] `Cargo.toml` (`[workspace.package].version`) es la versión a publicar.
- [ ] `CHANGELOG.md` tiene `## [<version>]` con fecha/estado y cambios.
- [ ] Árbol limpio (`git status --short` vacío) y `Cargo.lock` actualizado.
- [ ] `README.md` y `docs/instalacion.md` reflejan el estado real del release.

## 2. Calidad y gates

- [ ] `cargo fmt --all -- --check`.
- [ ] `cargo clippy --workspace --all-targets --all-features -- -D warnings`.
- [ ] `cargo test --workspace --all-features --locked -j 4`.
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features`.
- [ ] `cargo xtask check-specs`, `trace`, `contract`, `audit`.
- [ ] `cargo xtask check-architecture`, `check-size`, `check-unsafe`.
- [ ] `cargo xtask check-complexity`.
- [ ] `cargo xtask check-hygiene`.
- [ ] `cargo xtask check-duplication`.
- [ ] `cargo xtask check-features`.
- [ ] `cargo xtask api-manifest --check api-baseline.json`.
- [ ] `python scripts/check_ci_config.py`, `check_docs.py`, `check_disk.py`.
- [ ] Mutación: `cargo xtask mutation-score` ≥ 85 % (nightly) o ≥ 70 % pre-merge.

## 3. C-ABI y bindings

- [ ] `ruscadb_prepare`, `ruscadb_execute_prepared`, `ruscadb_prepare_free`
  exportados y probados (`spec_0211`).
- [ ] `ruscadb_search_quantized` y `ruscadb_search_filtered` documentados con
  ejemplo Python y probados (`vector_search_abi`).
- [ ] `ruscadb_version` y `ruscadb_capabilities` reportan versión/símbolos.
- [ ] Wrappers Python y Node exponen prepared; `python -m py_compile` y
  `node --check` pasan.
- [ ] Blobs: límite/streaming documentado (`get_range`, fuera del buffer pool).
- [ ] MCP documentado (`ruscadb mcp --db ./app.db`).

## 4. Benchmarks publicados

- [ ] `docs/release-benchmarks.md` con recall@5/p50 de exact, binary,
  quantized y filtered, y fecha/hardware de la medición.
- [ ] El script de reproducción (`SWARMIND/scripts/bench_ruscadb_search.py`)
  está referenciado.

## 5. Empaquetado y publicación

- [ ] `release.yml` construye los 8 targets (`x86_64/aarch64` × Linux
  gnu/musl, Windows MSVC, macOS).
- [ ] Cada target publica `ruscadb-<target>.tar.gz` + `.sha256`.
- [ ] SBOM CycloneDX adjunto (`scripts/generate_sbom.py` →
  `ruscadb-sbom-cyclonedx.json`).
- [ ] Instaladores resuelven `releases/latest` y tienen fallback
  `cargo install --git ... --package ruscadb-cli --locked`.
- [ ] `python scripts/check_release_assets.py --dry-run` OK.
- [ ] Tag `v<version>` creado y pusheado (operativo; requiere permisos).
- [ ] Assets verificados tras publicar (descarga + checksum + smoke
  `ruscadb version`).

## 6. Post-release

- [ ] `ruscadb version` y `ruscadb capabilities` reportan la versión.
- [ ] Instalación limpia en Linux/Windows/macOS (o CI de release).
- [ ] CHANGELOG marcado como publicado y roadmap actualizado.
- [ ] Issues/known gaps enlazados (`docs/RuscaDB-gap-register.md`).

## Evidencia de cierre

```text
cargo test --workspace --all-features --locked -j 4
cargo clippy ... -D warnings
cargo doc ... -D warnings
cargo xtask check-specs / trace / contract / audit
python scripts/check_release_assets.py --dry-run
python scripts/check_release_checklist.py --dry-run
```

Los ítems operativos (tag/push) se documentan como pendientes hasta que una
persona con permisos los ejecute; el gate offline no los simula.
