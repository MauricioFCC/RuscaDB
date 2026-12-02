---
id: SPEC-0214
feature: architecture_size_ratchet
status: implemented
maturity: real
owner: architecture-team
appetite_days: 2
boundaries:
  crates: [xtask]
  files: [crates/xtask/src/guards.rs, crates/xtask/src/main.rs, architecture.toml, size-baseline.txt]
  out_of_scope:
    - refactor de los ficheros grandes (se hace después, guiado por este gate)
    - endurecer lints o `unsafe` por fichero
    - cambios de API pública
fr:
  - { id: FR-0214-01, desc: "`cargo xtask check-size` mide las líneas de cada `.rs` de `crates/**/src` y falla si un fichero supera su presupuesto del baseline" }
  - { id: FR-0214-02, desc: "`size-baseline.txt` versiona `ruta|líneas` solo para ficheros por encima del umbral (default 800); el resto no se lista" }
  - { id: FR-0214-03, desc: "`--update` regenera el baseline y rechaza cualquier subida (ratchet solo baja), con mensaje accionable" }
  - { id: FR-0214-04, desc: "el gate corre en T1 junto a `check-architecture` (mismo paso de CI, sin workflow nuevo)" }
nf:
  - { id: NF-0214-01, desc: "0 dependencias nuevas; recorrido O(n) sobre las líneas del árbol (una pasada)" }
  - { id: NF-0214-02, desc: "salida determinista (rutas ordenadas, separador `|`) y errores con WHAT+WHY+WHERE" }
  - { id: NF-0214-03, desc: "docstrings ES; ≤30 líneas por función; sin unwrap/expect en producción" }
acceptance_criteria:
  - id: AC-0214-01
    given: un fichero listado en `size-baseline.txt` que crece una línea
    when: se ejecuta `cargo xtask check-size`
    then: falla citando ruta, líneas medidas y presupuesto
    test: test_ac_0214_01_growth_over_budget_fails
  - id: AC-0214-02
    given: un `.rs` nuevo por encima del umbral que no está en el baseline
    when: se ejecuta `cargo xtask check-size`
    then: falla como "fichero nuevo sin presupuesto" (no se auto-inscribe)
    test: test_ac_0214_02_new_god_file_fails
  - id: AC-0214-03
    given: un baseline con un presupuesto mayor que el medido
    when: se ejecuta `cargo xtask check-size --update`
    then: baja el valor al medido y nunca lo sube (subida ⇒ error)
    test: test_ac_0214_03_update_only_lowers
  - id: AC-0214-04
    given: el árbol actual con 21 ficheros > 800 líneas (incluidos los 14 > 1 000)
    when: se genera el baseline inicial
    then: contiene exactamente esos 21 ficheros (sin listar los que caben bajo el umbral)
    test: test_ac_0214_04_baseline_lists_only_over_threshold
exit_criteria:
  - cargo fmt --all -- --check
  - cargo clippy --workspace --all-targets --all-features -- -D warnings
  - cargo test --workspace --all-features
  - cargo xtask check-size
  - cargo xtask check-architecture
  - cargo xtask trace / contract verdes
rollback:
  - Revertir `check-size` y su variante en `main.rs`; borrar `size-baseline.txt`.
  - Quitar el paso de T1/CI; el resto del gate queda intacto.
sandbox:
  - Crear un fichero temporal de 900 líneas bajo `crates/**/src` y verificar que `check-size` falla; borrarlo después.
---

# SPEC-0214 — Ratchet de tamaño de fichero (solo baja)

## Contexto

La auditoría `docs/research/frontier-2026-12-02-architecture-audit.md` (2026-12-02)
mide 14 ficheros de más de 1 000 líneas y un máximo de 2 829
(`ruscadb-ffi/src/lib.rs`). RuscaDB ya congela dependencias
(`architecture.toml`) y `unsafe` (`unsafe-allowlist.toml`), pero **no el tamaño
estructural**: un PR puede engordar un god-file sin señal. Misellium ya usa
este patrón (`tests/architecture_fitness.rs`, `config/function-size-baseline.txt`)
y la metodología Go del repo (`frontier-2026-11-30-go-methodology.md`) lo
recomienda como fitness function: medir, congelar y no volver a crecer.

## Superficie

- `crates/xtask`: subcomando `check-size` (+ `--update`) y su test.
- `size-baseline.txt`: una línea `ruta|lineas` por fichero por encima del
  umbral; cabecera con el comando que lo regenera.
- T1/CI: el paso nuevo entra en el mismo job que `check-architecture`.
- **Fuera**: no se dividen ficheros en esta spec (P2/P4 de la auditoría), no se
  tocan lints ni `unsafe`, no cambia la API pública.

## Notas de diseño

- **Umbral 800** (configurable en `[size] threshold` de `architecture.toml`):
  congela 21 de los 171 ficheros (12 %) y deja fuera el resto; bajarlo es una
  decisión explícita.
- **Baseline solo baja**: `--update` compara con el baseline previo y rechaza
  subidas, para que no se "lave" un crecimiento con un comando.
- **Fichero nuevo > umbral ⇒ rojo**: no se auto-inscribe; obliga a justificar
  el diseño o a dividir antes del merge.
- Alternativas descartadas: usar `cargo-modules`/`clippy::too_many_lines`
  (mide funciones, no ficheros y no versiona el presupuesto) y un `#[deny]`
  de rustc (no permite baseline por fichero).
- Implementada: `guards::check_size` + `size_scan`/baseline, comando
  `check-size [--update]` y tests `test_ac_0214_*` en `crates/xtask`.
