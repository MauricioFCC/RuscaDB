# Frontera: xtask como guardian de calidad y trinquete (2026-12-23)

> **Fecha**: 2026-12-23. **Tarea explicita**: revisar que tareas adicionales
> necesita `xtask` para supervisar calidad, optimizacion y mejores practicas,
> con investigacion de frontera y estado del arte.
> **Alcance**: auditoria del guardian actual (`crates/xtask` + CI T1), hipotesis
> comparadas y adopcion de las tres tareas que cierran brechas reales sin
> anadir dependencias al harness.

## 1. Fuentes leidas

| Fuente | URL | Aporte |
|---|---|---|
| Clippy, Lint Configuration | https://doc.rust-lang.org/clippy/lint_configuration.html | Umbrales de complejidad (`cognitive-complexity-threshold` default 25, `too-many-lines-threshold` default 100), `allow-unwrap-in-tests` / `allow-expect-in-tests` / `allow-panic-in-tests`, lints `unwrap_used`, `expect_used`, `dbg_macro` |
| Rust API Guidelines checklist | https://rust-lang.github.io/api-guidelines/checklist.html | C-GOOD-ERR (errores bien comportados), C-QUESTION-MARK (ejemplos sin `unwrap`), C-FAILURE (documentar errores/panicos) |
| Martin Fowler, foreword *Building Evolutionary Architectures* | https://martinfowler.com/articles/evo-arch-forward.html | Fitness functions como feedback continuo para arquitectura evolutiva |
| Thoughtworks, *Fitness function-driven development* | https://www.thoughtworks.com/insights/articles/fitness-function-driven-development | Una fitness function se escribe como prueba/gate y debe ser objetiva y no ambigua |
| cargo-mutants | https://mutants.rs/ | Mutation testing para Rust; encaja con `xtask mutation-score` ya existente |
| cargo-semver-checks | https://github.com/obi1kenobi/cargo-semver-checks | Deteccion de rupturas semver via rustdoc JSON; ya integrado en workflow semver |
| Rust Reference, conditional compilation | https://doc.rust-lang.org/reference/conditional-compilation.html | `#[cfg(feature = "...")]`, `all`/`any`/`not`; se usa para excluir `#[cfg(test)]` en los escaneos |

## 2. Foto actual de xtask (auditoria)

`xtask` ya cubre la estructura y el contrato SDD:

| Dimension | Comando existente | Estado |
|---|---|---|
| Fronteras y ciclos | `check-architecture` | Gate T1 |
| Tamano de fichero (ratchet) | `check-size [--update]` | Gate T1 (21 ficheros con baseline) |
| `unsafe` y presupuesto | `check-unsafe` | Gate T1 |
| Trazabilidad spec-test | `check-specs`, `trace`, `contract`, `audit` | Gate T1 |
| RED-first | `red` | Gate PR |
| Commits y changelog | `check-commits`, `check-changelog` | Gate PR |
| Performance | `bench-gate` | JSON baseline/head |
| Mutacion | `mutation-score` | Nightly |
| API y GC | `api-manifest --check`, `gc` | Release/CI |
| Orientacion | `how` | Solo lectura |

Brechas medidas el 2026-12-23 (solo codigo de produccion, excluyendo
`#[cfg(test)]`):

1. **Complejidad por funcion (FF-06 del roadmap)**: pendiente. `check-size`
   congela el fichero, pero una funcion de 282 lineas/57 decisiones
   (`crates/ruscadb-query/src/lexer.rs:424`) o 214 lineas/54 decisiones
   (`crates/ruscadb/src/table_api.rs:1051`) pasan sin senal. Hay 148 funciones
   sobre el objetivo FF-06 (60 lineas / complejidad 10).
2. **Higiene de produccion**: `audit` solo busca `todo!`/`unimplemented!` y lo
   hace sobre todo el texto Rust (incluidos tests). No bloquea `.unwrap()`,
   `.expect(`, `panic!(`, `dbg!(`, `todo!`/`unimplemented!` en produccion. Al
   excluir tests queda 1 hit real en `crates/ruscadb-ffi/src/lib.rs:1289`
   (trivial de corregir) y 0 en el resto.
3. **Manifiesto de features**: `tests/feature_matrix.rs` y
   `spec_0187_operability.rs` lo validan al correr tests, pero el job de
   arquitectura (que no compila tests) no lo verifica; `FEATURES` ya tuvo un
   drift real de 71 vs 77 features (SPEC-0261).
4. **Lints de calidad en `warn`** (hallazgo G2 de
   `docs/research/frontier-2026-12-02-architecture-audit.md`): `missing_docs`,
   `unwrap_used` y `expect_used` siguen en `warn`; `cargo clippy -- -D warnings`
   los promueve en CI, pero una ejecucion local sin `-D warnings` o un futuro
   cambio de CI podria degradarlos en silencio.

## 3. Hipotesis evaluadas

Criterios: **accuracy** (detecta lo que dice), **latency** (coste por gate),
**scalability** (coste al crecer), **robustness** (sin falsos positivos y
accionable), **reproducibility** (mismo resultado en cualquier maquina).

| # | Hipotesis | Accuracy | Latency | Scalability | Robustness | Reproducibility | Veredicto |
|---|---|---|---|---|---|---|---|
| H1 | Adoptar `clippy::cognitive_complexity` + `clippy::too_many_lines` en `deny` con defaults 25/100 | Alta (AST Clippy) | Baja (ya corre clippy en T1) | O(F) dentro de clippy | Baja: sin baseline, 148 funciones FF-06 ya violan; `#[allow]` lo evade | Media (depende de version de Clippy) | **Rechazada como sustituto del ratchet**; se conservan los lints de higiene en `deny` |
| H2 | Escaner textual propio en `xtask` para complejidad por funcion + baseline `complexity-baseline.txt` (solo baja) | Media (formula documentada y probada; no sustituye AST) | Baja (una pasada O(L)) | O(L + F), memoria O(B) | Alta: ignora strings/comentarios/`cfg(test)`, errores con `ruta:linea`, no auto-inscribe | Alta (zero deps, deterministico) | **Elegida** (cierra FF-06) |
| H3 | Integrar herramientas externas como gates de `xtask` (`cargo-machete`, `cargo-udeps`, `rust-code-analysis`) | Alta en su dominio | Media/Alta (compilan/descargan herramienta) | O(L) o O(deps) | Media: requiere toolchain/nightly/red | Baja: versiones externas, no offline | **Rechazada en este ciclo**: `xtask` es `std + serde_json`, CI offline; ya hay `cargo-deny`/`cargo-mutants`/`cargo-semver-checks` en workflows |
| H4 | `check-features` en `xtask` (manifiesto `FEATURES` ↔ `[features]`) + `check-hygiene` de produccion | Alta (validacion exacta de contrato) | Muy baja (O(F) texto) | O(F + L) | Alta: falla con nombre y archivo:linea; ignora tests | Alta | **Elegida** |

Decision final: **H2 + H4**, mas el endurecimiento de lints de H1 en su parte
compatible: `missing_docs`, `unwrap_used` y `expect_used` pasan a `deny` en
`[workspace.lints]` (la produccion ya tiene 0 `unwrap/expect` tras corregir el
unico hit de FFI; `cargo clippy --all-targets --all-features -D warnings` ya
estaba verde).

## 4. Gap analysis y tareas resultantes

| Tarea nueva | Comando | Brecha que cierra | Evidencia de exito |
|---|---|---|---|
| Ratchet de complejidad por funcion | `cargo xtask check-complexity [--update]` | FF-06 pendiente; deuda congelada que solo baja | `complexity-baseline.txt`; funcion que crece o nueva sobre umbral => exit 1 |
| Higiene de produccion | `cargo xtask check-hygiene` | `unwrap`/`expect`/`panic!`/`todo!`/`unimplemented!`/`dbg!` fuera de tests | 0 hits en produccion; tests ignorados |
| Contrato de features | `cargo xtask check-features` | Drift `FEATURES` vs `Cargo.toml` detectado sin compilar | `FEATURES` = 77 claves; `default` e implicaciones validas |
| Politica de lints | `[workspace.lints]` en `Cargo.toml` | G2 de auditoria de arquitectura | `missing_docs`, `unwrap_used`, `expect_used` = `deny` |
| Cableado T1 | `ci.yml` job `architecture` + release gate + docs | Los guards no existen si no corren en CI | test de cableado en `crates/xtask` |

## 5. Diseno, formulas y complejidad

- **Metrica por funcion**:
  - `L(f) = end_line(f) - start_line(f) + 1` (lineas inclusivas desde `fn`
    hasta la llave de cierre de su cuerpo).
  - `C(f) = 1 + |{if, while, for, loop, match}| + n(&&) + n(||) + n(?)`,
    contabilizando tokens fuera de strings, comentarios y literales.
  - Umbrales en `architecture.toml` `[complexity]`: `max_lines = 60`,
    `max_cyclomatic = 10` (alineados con FF-06 del roadmap y con la practica de
    `<= 60` LOC; Clippy usa por defecto 100/25, mas laxos).
  - Se excluyen modulos `#[cfg(test)]` (incluido `all(test, ...)`) y ficheros
    `*_tests.rs`/`crash_tests.rs`.
- **Escaneo**: `O(L)` por fichero (una pasada de lexer para mapear llaves y
  tokens) y `O(F)` para construir funciones; total `O(L + F)` en tiempo y
  `O(B + F)` en memoria (`L` lineas, `F` funciones sobre umbral, `B` baseline).
- **Ratchet**: `baseline = {(clave, L, C) | L > max_lines o C > max_cyclomatic}`.
  - `check`: falla si una clave nueva aparece, o si `L_medida > L_base` o
    `C_medida > C_base`; error con `ruta:linea nombre (L/C) > presupuesto`.
  - `--update`: falla ante cualquier regresion/nueva; si no hay errores
    reescribe solo las entradas medidas (baja y poda; nunca sube ni
    auto-inscribe una funcion nueva).
- **Higiene**: `O(L)` sobre codigo saneado; prohibe `.unwrap()`, `.expect(`,
  `panic!(`, `todo!(`, `unimplemented!(`, `dbg!(` en produccion. Los tests y
  comentarios/strings quedan fuera; error `ruta:linea`.
- **Features**: `O(T)` sobre `Cargo.toml` y `features.rs`; compara conjuntos
  ordenados, valida duplicados en `FEATURES` y referencias bare de `default` e
  implicaciones contra las claves declaradas.

## 6. Que NO se aplica y por que

- **AST de Rust en `xtask`**: anadir `syn`/`rustc_parse` rompe la regla
  `std + serde_json` del xtask y el bootstrap offline; el escaneo textual con
  saneado de comentarios/strings/`cfg(test)` es suficiente para un ratchet
  monotono y queda acotado por tests adversariales.
- **Duplicacion de codigo (jscpd/CPD)**: alto ruido sin baseline curado;
  pospuesto hasta tener una metrica estable por bloque.
- **Dependencias no usadas (`cargo-machete`/`cargo-udeps`)**: requiere
  herramienta externa/nightly; `cargo-deny` ya cubre licencias/advisories/bans.
- **Lints `cognitive_complexity`/`too_many_lines` en `deny`**: sin baseline
  bloquearian 157 funciones existentes; el ratchet propio da la senal
  incremental sin congelar la ola de refactor.

## 7. Evidencia de cierre

- `cargo xtask check-complexity`: OK; 157 funciones sobre umbral 60/10
  congeladas en `complexity-baseline.txt`; las funciones nuevas de
  `source`/`complexity`/`hygiene`/`features` entran por debajo del umbral.
- `cargo xtask check-hygiene`: OK; 0 marcadores prohibidos en 222 ficheros de
  produccion (el unico `unwrap` real de `ruscadb-ffi` se elimino).
- `cargo xtask check-features`: OK; 77 features publicas, `default` e
  implicaciones coherentes.
- `cargo test -p xtask`: 64 unitarios + 36 de integracion, 0 fallos.
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`: OK
  con `missing_docs`/`unwrap_used`/`expect_used` en `deny`.
- Latencia medida del binario compilado (Windows/MSVC, incluye arranque):
  `check-complexity` ~1.22 s, `check-hygiene` ~0.77 s, `check-features` ~0.02 s.
