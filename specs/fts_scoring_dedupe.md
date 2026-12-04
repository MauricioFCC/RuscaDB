---
id: SPEC-0223
feature: fts_scoring_dedupe
status: implemented
maturity: real
owner: fts-team
appetite_days: 1
boundaries:
  crates: [ruscadb]
  files: [crates/ruscadb/src/fts_scoring.rs, crates/ruscadb/src/fts_advanced.rs, docs/research/frontier-2026-12-03-fts-scoring-dedupe.md, docs/specs-index.md, CHANGELOG.md]
  out_of_scope:
    - normalización Unicode NFC/NFD del índice (requiere dependencia y spec propia)
    - algoritmos bit-parallel o umbral de Ukkonen (los términos son cortos)
    - cambios de API pública (firmas de `FuzzyScorer`)
fr:
  - { id: FR-0223-01, desc: "`FuzzyScorer` reutiliza `FuzzyMatcher::levenshtein` y no mantiene una segunda copia de la distancia de edición" }
  - { id: FR-0223-02, desc: "la similitud normaliza por número de caracteres (code points), no por bytes UTF-8" }
  - { id: FR-0223-03, desc: "la similitud queda en [0.0, 1.0] para cualquier par de cadenas, incluidas las no ASCII" }
nf:
  - { id: NF-0223-01, desc: "0 dependencias nuevas; se borra código (ΔLíneas < 0)" }
  - { id: NF-0223-02, desc: "0 cambios de firma pública; `score` y `rank` conservan su contrato" }
  - { id: NF-0223-03, desc: "docstrings ES; ≤30 líneas por función; sin unwrap/expect nuevos" }
acceptance_criteria:
  - id: AC-0223-01
    given: los textos ASCII "hello" y "hallo"
    when: se calcula `FuzzyScorer::score` con el mismo BM25 y peso
    then: el documento exacto puntúa más que el fuzzy (comportamiento previo intacto)
    test: test_ac_0223_01_ascii_intacto
  - id: AC-0223-02
    given: query "café" y documento "cafe" (1 edición, 4 caracteres)
    when: se calcula la similitud con peso 1.0
    then: la similitud es 0.75 (normaliza por caracteres, no por 5 bytes)
    test: test_ac_0223_02_unicode_por_caracteres
  - id: AC-0223-03
    given: cualquier par de cadenas, incluidas no ASCII y vacías
    when: se calcula `FuzzyScorer::score`
    then: la similitud está en [0.0, 1.0] y dos cadenas idénticas dan 1.0
    test: test_ac_0223_03_similitud_acotada
  - id: AC-0223-04
    given: el módulo `fts_scoring`
    when: se busca una definición local de `levenshtein`
    then: no existe; la distancia viene de `crate::fts_advanced::FuzzyMatcher`
    test: test_ac_0223_04_sin_copia_local
  - id: AC-0223-05
    given: los textos "café" y "cafe" (1 edición, 4 caracteres)
    when: se calcula `FuzzyMatcher::similarity`
    then: la similitud es 0.75 (normaliza por caracteres) y queda en [0, 1] para cualquier par
    test: test_ac_0223_05_similarity_por_caracteres
exit_criteria:
  - cargo fmt --all -- --check
  - cargo clippy --workspace --all-targets --all-features -- -D warnings
  - cargo test --workspace --all-features
  - cargo xtask check-specs
  - cargo xtask trace / contract verdes
rollback:
  - Restaurar la función privada `levenshtein` y la normalización por `len()` en `fts_scoring.rs`.
  - Revertir la spec, el research y la entrada del CHANGELOG.
sandbox:
  - Ejecutar `cargo test -p ruscadb fts_scoring` con casos ASCII y Unicode antes y después.
---

# SPEC-0223 — Una sola distancia de Levenshtein y unidad de comparación explícita

## Contexto

`crates/ruscadb/src/fts_scoring.rs` mantenía una copia privada de la distancia
de Levenshtein ya implementada en `crates/ruscadb/src/fts_advanced.rs`
(`FuzzyMatcher::levenshtein`). Además, la normalización usaba `str::len()`
(bytes UTF-8) mientras la distancia se calcula sobre `char` (code points): con
texto no ASCII la similitud no corresponde a la definición y puede quedar
inflada.

Research: `docs/research/frontier-2026-12-03-fts-scoring-dedupe.md`
(fuentes leídas: Wikipedia *Levenshtein distance* y `strsim` 0.11; H1 adoptada,
H2/H3/H4 descartadas o diferidas con motivo).

## Superficie

- `crates/ruscadb/src/fts_scoring.rs`: se borra la copia privada y se usa
  `crate::fts_advanced::FuzzyMatcher::levenshtein`; la longitud pasa a
  `chars().count()`.
- Tests nuevos `test_ac_0223_*` en el mismo módulo.
- **Fuera**: normalización NFC/NFD del índice, algoritmos bit-parallel, firmas
  públicas y el resto de módulos FTS.

## Notas de diseño

- Se reutiliza la implementación existente en lugar de añadir `strsim`: el
  workspace evita dependencias nuevas sin necesidad y la función ya está
  testeada (`test_ac_0117_01_levenshtein`).
- La unidad de comparación es el **code point** (igual que
  `FuzzyMatcher::levenshtein`), y la normalización usa la misma unidad; la cota
  `|m−n| ≤ lev ≤ max(m,n)` garantiza similitud en `[0, 1]`.
- Caso `max_len == 0` (ambas cadenas vacías) se mantiene en `1.0` (igualdad).
- `FuzzyMatcher::similarity` tenía el mismo defecto (bytes vs caracteres) y se
  alinea con la misma unidad (`AC-0223-05`); ambas superficies normalizan igual.

## Complejidad

| Aspecto | Antes | Después |
|---|---|---|
| Implementaciones de Levenshtein | 2 | 1 |
| Coste de `score` | `O(m·n)` | `O(m·n)` (sin cambio; se elimina duplicado) |
| Unidad de `max_len` | bytes | caracteres |

## Tests adversariales

- ASCII: el comportamiento previo no cambia (`hello` > `hallo`).
- Unicode: `café` vs `cafe` ⇒ similitud `0.75` (antes `0.80`).
- Cadenas vacías e idénticas ⇒ `1.0`; similitud siempre en `[0, 1]`.
- Verificación de que no queda una `fn levenshtein` local en el módulo.
