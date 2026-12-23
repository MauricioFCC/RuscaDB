# FTS fuzzy scoring: una sola distancia y unidad de comparación explícita (2026-12-03)

> Ciclo frontera aplicado al crate `ruscadb` (módulo `fts_scoring`). Método:
> lectura del código actual, medición del duplicado y contraste con fuentes
> públicas. El cambio propuesto es **eliminar una copia** de Levenshtein y
> fijar la unidad de comparación (caracteres, no bytes).

## 1. Foto medida

| Hecho | Evidencia |
|---|---|
| `fts_scoring` define su propia `levenshtein` privada | `crates/ruscadb/src/fts_scoring.rs:44-58` |
| `fts_advanced::FuzzyMatcher` ya implementa la misma distancia | `crates/ruscadb/src/fts_advanced.rs:9-23` |
| Ambas operan sobre `Vec<char>` (code points) | mismo algoritmo, `chars().collect()` |
| La normalización usa `query_term.len()` / `doc_term.len()` (bytes UTF-8) | `fts_scoring.rs:16` |
| `FuzzyMatcher::similarity` también normaliza por bytes | `fts_advanced.rs:32` (`a.len().max(b.len())`) |
| Consecuencia | para texto no ASCII la similitud puede superar el rango válido o quedar inflada |
| Cobertura actual | `test_ac_0123_01_fuzzy_score` solo usa ASCII |

Ejemplo: `query = "café"` (4 caracteres, 5 bytes), `doc = "cafe"` (4 caracteres,
4 bytes). Distancia en caracteres = 1; `max_len` en bytes = 5 ⇒ similitud
`1 − 1/5 = 0.80` cuando el valor correcto es `1 − 1/4 = 0.75`.

## 2. Fuentes (leídas)

| Fuente | Aporte | Uso |
|---|---|---|
| Wikipedia, *Levenshtein distance* — <https://en.wikipedia.org/wiki/Levenshtein_distance> | La distancia se define sobre **secuencias de símbolos**; el resultado depende de si se comparan bytes, code units, code points o grafemas. La cota `|m−n| ≤ lev ≤ max(m,n)` exige que longitudes y distancia usen la misma unidad. | Normalizar por caracteres y calcular la distancia en caracteres. |
| `strsim` 0.11 (`levenshtein`, `normalized_levenshtein`) — <https://docs.rs/strsim/latest/strsim/> | Crate maduro que ofrece distancia y versión normalizada. | Alternativa evaluada y descartada: duplicaría una función ya presente y añade dependencia. |

## 3. Hipótesis

### H1 — Reutilizar `FuzzyMatcher::levenshtein` y normalizar por caracteres (adoptada)

Una sola implementación (la de `fts_advanced`), y `max_len` calculado con
`chars().count()`. Coste: borrar 15 líneas, añadir un `use` y un helper de
longitud. Beneficio: se elimina una copia mantenida en paralelo y se corrige la
unidad de comparación. `Δquality > 0 ∧ Δcost < 0`.

### H2 — Depender de `strsim` (descartada)

`strsim::levenshtein` ya existe, pero el workspace tiene política de 0
dependencias nuevas sin necesidad y RuscaDB ya implementa la función. Añadirla
para borrar una copia local no reduce superficie total.

### H3 — Algoritmo bit-parallel de Myers o umbral de Ukkonen (descartada)

Ambos mejoran la constante o dependen de `s` (distancia real), pero los términos
FTS son cortos (palabras) y el cuello de botella es el scoring BM25 por
documento, no la distancia. La complejidad extra no paga (SMP1/SMP3).

### H4 — Normalizar NFC/NFD antes de comparar (diferida)

La fuente advierte que texto canónicamente equivalente puede codificarse
distinto. Resolverlo exige `unicode-normalization` y una decisión de producto
sobre el índice (¿se normaliza al ingerir o al consultar?). Fuera del alcance de
este corte; queda como gap declarado.

## 4. Gap analysis

| Gap | Estado |
|---|---|
| Duplicado de Levenshtein en `fts_scoring` | **Se cierra** con H1. |
| Unidad bytes vs caracteres en la normalización | **Se cierra** con H1 (longitud en caracteres) en `FuzzyScorer` y en `FuzzyMatcher::similarity` (`AC-0264-05`). |
| Normalización Unicode (NFC/NFD) | Abierto; requiere spec propia y dependencia. |
| Otras copias de la distancia | `fts_advanced` y `fts_scoring` eran las dos únicas (`rg levenshtein`); no hay más. |

## 5. Decisión

Adoptar **H1**. Spec: `specs/fts_scoring_dedupe.md` (`AC-0264-01..04`).
