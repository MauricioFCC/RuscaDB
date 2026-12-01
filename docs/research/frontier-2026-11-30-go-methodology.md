# Frontera: metodología de Go aplicada a RuscaDB (2026-11-30)

> Investigación sobre cómo se creó Go y qué metodología de ingeniería es
> trasladable a RuscaDB, incluyendo el protocolo de reducción de complejidad
> `O(n²)→O(n)`/`O(n log n)`. Se anexa un resumen operativo a `AGENTS.md`.

## 1. Fuentes leídas

| Fuente | URL | Aporte |
|---|---|---|
| Go FAQ — Origins | https://go.dev/doc/faq | 21-sep-2007 whiteboard; compilador ene-2008; open source 10-nov-2009; problemas de C++/Java y objetivos |
| Go at Google (Rob Pike, SPLASH 2012) | https://go.dev/talks/2012/splash.article | builds lentos, dependencias incontroladas, dialectos, comprensión, tooling; simplicidad/ortogonalidad/composición |
| Do Less. Enable More (Go blog) | https://go.dev/blog/open-source | "do less, enable more"; equilibrio y rechazo deliberado de features |
| How Go was made (Gerrand, 2015) | https://go.dev/talks/2015/how-go-was-made.slide | spec primero, consenso de los 3 autores, mayoría de propuestas rechazadas, "waiting for good design" |
| Expressiveness of Go (Pike, 2010) | https://go.dev/talks/2010/ExpressivenessOfGo-2010.pdf | simple, ortogonal, sucinto, seguro; menos keywords |
| Less is exponentially more (Pike, 2012) | https://commandcenter.blogspot.com/2012/06 | reacción a C++; simplicaciones deliberadas; "less can be more" |
| The Go Programming Language and Environment (CACM 2022) | https://cacm.acm.org/research/the-go-programming-language-and-environment | foco en el entorno de ingeniería, no solo el lenguaje |
| Go 1 compatibility promise | https://go.dev/doc/go1compat | evolución aditiva y compatibilidad de fuente |

## 2. Cómo se creó Go (síntesis)

1. **Problema primero**: el equipo (Griesemer, Pike, Thompson) partió de dolores
   reales de ingeniería (builds de 45 min, dependencias, complejidad de C++),
   no de una feature nueva.
2. **Spec antes que código**: el primer commit fue un borrador de especificación;
   el compilador se escribió después para explorar el diseño.
3. **Consenso y rechazo**: una feature entraba solo si los tres la consideraban
   necesaria; la mayoría de propuestas se rechazaron.
4. **Esperar el buen diseño**: `fmt` esperó a `reflect`; no se aceptó una API
   mediocre por presión de plazo.
5. **Simplicidad + ortogonalidad + composición**: conceptos que combinan limpio;
   interfaces pequeñas; sin jerarquías de tipos.
6. **Errores como valores**: sin excepciones; errores explícitos y accionables.
7. **Concurrencia CSP**: goroutines/channels; el runtime gestiona el multiplexado.
8. **Tooling de serie**: `gofmt`, `go test`, `go vet`, `go doc`, `go mod`.
9. **Compatibilidad**: promesa Go 1; evolución aditiva, no revolución.
10. **"Do less, enable more"**: resolver pocas cosas bien y dejar que el
    ecosistema componga.

## 3. Hipótesis de aplicación a RuscaDB

| # | Hipótesis | Veredicto |
|---|---|---|
| H1 | Copiar features de Go (goroutines, GC, interfaces) | **Rechazada**: Rust ya aporta ownership, traits y `Result`; añadir runtime/GC sería un coste sin beneficio |
| H2 | Adoptar la **metodología de ingeniería** (simplicidad, ortogonalidad, tooling, compatibilidad, medir) | **Elegida** |
| H3 | Aplicar solo optimizaciones de rendimiento aisladas | **Insuficiente**: no corrige complejidad accidental ni disciplina de diseño |

## 4. Matriz de traslación

| Go | RuscaDB | Regla operativa |
|---|---|---|
| `gofmt` | `cargo fmt` | formato determinista, sin discusión de estilo |
| `go vet`/`go test` | `cargo clippy`, `cargo test` | el tooling es parte del lenguaje del proyecto |
| `go doc` | `cargo doc` + docs ES | documentación ejecutable y cercana al código |
| `go.mod`/`go.sum` | `Cargo.lock` | dependencias fijadas y reproducibles |
| errores como valores | `Result<T, RuscaError>` | sin excepciones ni `unwrap` en producción; WHAT+WHY+WHERE |
| interfaces pequeñas | traits/ports hexagonales | depender de abstracciones; adapters no se conocen |
| CSP/channels | single-writer + group commit + locks | un dueño de escritura; no compartir estado mutable |
| spec primero | `specs/*.md` + ACs | sin spec/AC testeable no hay implementación |
| compatibilidad Go 1 | ABI aditivo + semver | símbolos nuevos, no romper firmas; deprecación explícita |
| "do less" | KISS + alcance acotado | rechazar features que no paguen su complejidad |

## 5. Protocolo de reducción de complejidad (`O(n²)→O(n)`)

Go no promete magia: mide, simplifica y elimina trabajo repetido. En RuscaDB:

1. **Medir antes**: benchmark N/2N/4N con el mismo hardware y dataset; registrar
   `t(N)`, `t(2N)`, `t(4N)` y el ratio.
2. **Oráculo congelado**: guardar la salida/AC del camino actual; el nuevo debe
   ser equivalente (filas, orden cuando aplique, efectos).
3. **Localizar el trabajo repetido**: I/O por fila, rebuild de índice por fila,
   parseo por bind, `Vec::contains` en bucles, serialización de catálogo por
   operación.
4. **Sustituir por lote/streaming**: `insert_many`, `finalize()` una vez,
   `insert_batch` HNSW, AST reutilizado, JSONL con chunks, `execute_stream`.
5. **Fórmula antes→después**: documentar `O(·)` y el invariante de memoria.
6. **Gate de linealidad**: `t(2N)/t(N) ≤ 2.5` (o el umbral justificado) y test de
   equivalencia contra el oráculo; no aceptar "parece más rápido".
7. **Instrumentar**: contadores (`index_build_count`, builds CSR) para que el
   test detecte regresiones, no solo el benchmark.

Ejemplos ya aplicados: escritura por lotes (fsync/catálogo/build por lote),
HNSW `insert_batch`, AST de prepared para `SELECT $n`, Arrow `RecordBatch`,
JSONL con memoria `O(chunk)` y streaming de resultados `O(1)` en filas.

## 6. No aplicado

- **GC y goroutines**: Rust resuelve memoria y concurrencia con ownership,
  threads y `Mutex`; no se introduce runtime.
- **Interfaces implícitas**: Rust exige `impl` explícito; se compensa con traits
  pequeños y puertos hexagonales.
- **Genéricos tardíos de Go**: Rust ya los tiene; no se relaja el tipado.
- **Copiar la sintaxis**: se adopta la metodología, no el lenguaje.
