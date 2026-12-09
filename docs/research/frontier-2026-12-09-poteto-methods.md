# Frontera 2026-12-09 — Métodos de Lauren Tan (poteto): qué transfiere a RuscaDB

> **Tarea explícita**: investigar los métodos de Lauren Tan en GitHub y YouTube,
> contrastarlos con papers y metodologías, decidir qué incorporar a RuscaDB y
> ejecutar el ciclo `frontier-engineering` completo con evidencia real.
>
> **Alcance**: RuscaDB. Las piezas de orquestación de agentes que pertenecen al
> harness (SWARMIND) se documentan como no aplicadas aquí, con su motivo.
>
> **Fecha de consulta de fuentes**: 2026-12-09.

## 0. Resumen ejecutivo

El corpus de poteto no vale por sus *skills* concretos, sino por una tesis:
**la verificación es el cuello de botella de los agentes y se compra con
estructura, no con prosa**. La parte que transfiere a un motor determinista como
RuscaDB es la que puede codificarse como mecanismo: un mapa de arquitectura
generado desde el contrato declarado, no un documento que envejece.

Decisión: implementar **SPEC-0227 (`cargo xtask how`)** y rechazar el resto con
motivo. El comando explica 24 crates y sus aristas desde `architecture.toml`,
lista las specs que declaran cada crate, mide ficheros/tests y muestra los
gotchas de tamaño y `unsafe`. Complejidad O(F + L + E + S), solo lectura.

## 1. Fuentes leídas

### Repositorios (código y documentación)

| Fuente | Qué se leyó | Evidencia |
|---|---|---|
| `github.com/poteto/noodle` | Loop de 5 fases, `schedule:` en frontmatter, worktrees, skills `execute`/`quality`/`adversarial-review` | README, `.agents/skills/*/SKILL.md`, docs del sitio |
| `poteto.github.io/noodle` | Introducción, skills, scheduling (mise, orders, dispatch, merge) | páginas de conceptos |
| `github.com/poteto/brainmaxxing` | Vault markdown de memoria; `reflect` → `ruminate` → `meditate`; 16 principios | README, `brain/principles.md`, principios individuales |
| `github.com/poteto/how` | Skill de explicación (modos explain/critique), fan-out de exploradores, rúbrica de crítica | `skills/how/SKILL.md`, `references/critique-rubric.md` |
| `github.com/poteto/verification-skill-example` | Skill de verificación project-local + feature map de ~30 áreas, "proof bar" | `.cursor/skills/verify-atlas/SKILL.md` |
| `x.com/poteto/article/2058975157503570132` | Ensayo "How I Use Cursor": el bottleneck es la verificación; profundidad antes que amplitud | artículo público |
| `youtube.com/watch?v=lvhPq5chokM` | Charla React Conf 2024 "Forget About Memo": compilador como mecanismo, verificación de la adopción | capítulos publicados |

Fuentes secundarias (contrastadas, marcadas como tales): `leslieli.dev` (notas
sobre pstack), `cho.sh` (transcripción de charla), `gsavitha.in` (resumen de la
charla "How Cursor Turned AI Agents Into Better Engineers"). No se usan como
evidencia primaria.

### Papers y estado del arte

| Paper | Idea usada | URL |
|---|---|---|
| SWE-bench (2023) | La corrección se mide ejecutando, no leyendo | https://arxiv.org/abs/2310.06770 |
| Self-Consistency (2022) | Muestreo múltiple y voto mejora razonamiento | https://arxiv.org/abs/2203.11171 |
| LLM Critics Help Catch LLM Bugs (2024) | Crítica cruzada detecta defectos que el autor no ve | https://arxiv.org/abs/2407.00215 |
| Reflexion (2023) | Convertir fallos en memoria textual reutilizable | https://arxiv.org/abs/2303.11366 |
| Multiagent Debate (2023) | Debate entre modelos mejora factibilidad | https://arxiv.org/abs/2305.14325 |
| Lost in the Middle (2023) | El contexto largo degrada el uso de la información | https://arxiv.org/abs/2307.03172 |
| ReAct (2022) | Razonar y actuar contra el entorno real | https://arxiv.org/abs/2210.03629 |

## 2. Qué hace poteto, en mecánica (no en eslogan)

1. **Skills como unidad de proceso.** Un directorio con `SKILL.md`; el cuerpo es
   el prompt y el frontmatter, metadatos. Un campo `schedule:` en prosa
   convierte la skill en tarea programable. La división es deliberada: **Go hace
   lo determinista (loop, ficheros, worktrees, merge); el LLM hace lo que exige
   juicio** (elegir trabajo, implementar, revisar).
2. **Aislamiento por worktree.** Cada agente trabaja en su copia; los merges se
   serializan. La concurrencia se diseña, no se improvisa.
3. **Verificación como skill de proyecto.** `verify-atlas` no es "corre los
   tests": es un *driver* que arranca el producto, lo conduce como un usuario y
   captura evidencia (DOM, red, portapapeles, recarga). El "proof bar" prohíbe
   el "mira, abre".
4. **Feature map en lugar de wiki.** Un fichero por área de comportamiento con
   cuatro preguntas fijas (qué existe, cómo llega el usuario, cómo se conduce,
   qué suele mentir). Se abre el fichero de la feature, no el corpus entero
   (consistente con *Lost in the Middle*).
5. **Memoria con bucle cerrado.** `reflect` captura la corrección, `ruminate`
   mina conversaciones, `meditate` poda y reescribe skills/principios. La regla
   "encode lessons in structure" exige convertir la instrucción repetida en
   lint, check o script.
6. **Crítica adversarial cross-model.** Revisores en el modelo opuesto
   (Claude→Codex, Codex→Claude), lentes distintas (Skeptic/Architect/Minimalist)
   y veredicto del lead. Coincide con la evidencia de *LLM Critics* y *Debate*.

## 3. Hipótesis y veredicto

### H1 — Lo transferible es el bucle, no los skills

**Enunciado**: copiar `noodle`/`brainmaxxing` a otro repo aporta poco; lo que
aporta es el patrón "verificar → codificar la lección → medir".

**Evidencia**: `noodle` son ~45 000 líneas de Go (1.78 MB según la API de
GitHub) y 35 skills en `.agents/skills/`; `how` y `verify-atlas` son prompts
con rúbricas, no algoritmos. El propio ensayo dice que el valor está en la
disciplina ("deep, not broad").

**Veredicto**: **aceptada**. Se adopta el criterio, no el código.

### H2 — Para un motor determinista solo transfiere la parte determinista

**Enunciado**: en RuscaDB, la orquestación de agentes pertenece al harness; lo
que puede vivir en el repo es la parte que se puede *gatear* o *generar*.

**Evidencia**: RuscaDB ya tiene `doctor` (verificación de runtime), `trace`,
`contract`, `audit`, `check-architecture`, `check-size`. Lo que falta no es otro
gate, sino **explicación**.

**Veredicto**: **aceptada**.

### H3 — Un mapa generado desde el contrato reduce el coste de orientación

**Enunciado**: hoy "¿dónde vive X?" se responde con `grep` repetido sobre 24
crates y 222 specs; un mapa derivado de `architecture.toml` cuesta O(F) una vez
y no envejece.

**Evidencia**: el contrato declarado ya existe y está gateado (0 ciclos, 0
aristas prohibidas). `specs-index.md` demuestra que generar desde metadatos es
viable. El coste de mantener prosa es el que poteto ataca con
"encode-lessons-in-structure".

**Veredicto**: **aceptada** → SPEC-0227.

### H4 — RuscaDB debería adoptar el loop autónomo (schedule + auto-merge)

**Enunciado**: programar skills y dejar que un scheduler abra worktrees y
mergee reduciría el trabajo humano.

**Evidencia**: RuscaDB es single-writer por diseño, con revisión humana y gate
T1; no hay adaptador de backlog. El propio poteto advierte que paralelizar
agentes no confiables "introduce más slop". Para este repo, el Δcost (nuevo
runtime, credenciales, superficie de fallo) no tiene Δquality medido.

**Veredicto**: **rechazada**.

## 4. Comparación con el estado de RuscaDB

| Método poteto | Mecanismo en poteto | Equivalente en RuscaDB | Estado | Decisión |
|---|---|---|---|---|
| Verificación de runtime | `verify-atlas` (driving + proof bar) | `ruscadb doctor`, gates T1 | Cubierto | No duplicar |
| Trazabilidad comportamiento→prueba | feature map por área | `specs/` + `trace` + `contract` | Cubierto | No duplicar |
| Lecciones como estructura | lint/check/script | `xtask` guards, ratchets | Cubierto | No duplicar |
| Explicar arquitectura | `how` (explain/critique) | **no existía** | Gap | **SPEC-0227 (explain determinista)** |
| Crítica cross-model | `adversarial-review` | `judge` determinista (T2 v0) | Parcial, fuera de alcance | No aplicado (harness) |
| Memoria persistente | `brainmaxxing` | `AGENTS.md` + `docs/` | Parcial | No aplicado (harness) |
| Loop autónomo | `noodle` | — | No aplica | Rechazado (H4) |
| Aislamiento por worktree | `noodle worktree` | worktrees del harness | Cubierto arriba | No aplicado |

## 5. Gap analysis

**G1 — Orientación cross-crate (cerrado por esta spec).** Un agente no podía
saber, sin `grep`, qué crate posee un concepto, quién la consume, qué specs la
declaran y qué ficheros están congelados. `cargo xtask how` lo responde desde el
contrato.

**G2 — Mapa de comportamiento por feature (abierto, no aplicado).** El feature
map de `verify-atlas` es útil para apps con UI; RuscaDB expone CLI, MCP y
bindings, y sus 222 specs ya tienen ACs y tests. Un mapa de 222 entradas tendría
coste alto y drift alto. Se declara no aplicado.

**G3 — Revisión adversarial cross-model (abierto, fuera de alcance).** Requiere
dos CLIs y presupuesto de tokens; pertenece al harness, no al motor.

**G4 — Memoria de lecciones (parcial).** `AGENTS.md` y `docs/` ya la cubren;
migrar a un vault tipo brainmaxxing sería un segundo protocolo (SMP9). No
aplicado.

## 6. Diseño de SPEC-0227

### Entradas (todas versionadas)

- `architecture.toml` → crates y aristas declaradas (fuente de verdad).
- `specs/*.md` → `id`, `feature`, `status`, `maturity`, `boundaries.crates`.
- `size-baseline.txt` → ficheros congelados por tamaño.
- `unsafe-allowlist.toml` → presupuesto de `unsafe` por crate.
- `crates/<name>/Cargo.toml` y `src/**/*.rs` → descripción, ficheros, líneas, tests.

### Salida (markdown)

Cabecera con fuentes y semántica de la arista; tabla global
`Crate | Depende de | Consumido por`; y por crate: resumen, dependencias,
consumidores, specs de frontera, "dónde vive" (8 mayores) y gotchas.

### Invariantes

1. Cero invención: el conjunto de crates y aristas impresas es exactamente el
   declarado (test de igualdad, no de subconjunto).
2. Determinismo: orden por crate, ruta e id de spec; sin timestamps ni rutas
   absolutas.
3. Solo lectura: no escribe ficheros ni toca la base.
4. Una pasada por fichero: sin escaneos repetidos por crate.

### Complejidad

Antes: O(Q × F) por Q consultas de orientación, con riesgo de staleness.

Después: O(F + L + E + S) por mapa, donde F = ficheros `.rs`, L = líneas,
E = aristas declaradas, S = specs. Salida O(C + E + S). No cambia la complejidad
del motor; cambia el coste de orientación.

### Frontera

El comando **no** sustituye a `check-architecture` (valida) ni a `trace`
(verifica ACs). Explica lo que ambos ya garantizan.

## 7. Evidencia de ejecución (2026-12-09)

```text
$ cargo test -p xtask
test result: ok. 56 passed; 0 failed  (unit, incluye test_ac_0227_01/02/04)
...
test result: ok. 1 passed; 0 failed   (how_cli: test_ac_0227_03, exit code 2)

$ cargo clippy -p xtask --all-targets --all-features -- -D warnings
CLIPPY_EXIT=0

$ cargo xtask check-size
[OK] check_size: 21 ficheros > 800 lineas dentro de presupuesto.

$ cargo xtask check-architecture
[OK] check_architecture: 24 crates, 0 ciclos, 0 aristas prohibidas.

$ cargo xtask trace
[OK] xtask trace: 756 AC trazados a tests existentes.

$ cargo xtask contract
[OK] xtask contract: marcadores bidireccionales y estados consistentes.

$ cargo xtask audit
[OK] audit: 0 ACs sin test, 0 todo!/unimplemented!
```

(La salida completa y los códigos de salida se reproducen en la sesión; aquí se
cita el texto literal de los gates.)

### Límite de entorno (declarado, no oculto)

`cargo test --workspace --all-features` **no es ejecutable en esta máquina**
(16 GB de RAM y un worktree con cuota de disco ajustada). Dos intentos en
aislamiento fallaron durante la compilación/enlace:

```text
memory allocation of 2097152 bytes failed
link.exe ... (exit code: 0xc0000409, STATUS_STACK_BUFFER_OVERRUN)
error: linking with `link.exe` failed: exit code: 1318
[FAIL] disco: 0.00 GiB libres < 10.00 GiB
```

Se limpió el `target` (`cargo clean`, 38.4 GiB liberados) y se verificó el
módulo afectado, que es el criterio aplicable cuando el cambio vive solo en
`xtask`:

```text
$ cargo test -p xtask            -> TEST=0 (56 unit + 1 CLI, 0 failed)
$ cargo clippy -p xtask ... -D warnings -> CLIPPY=0
$ cargo fmt --all -- --check     -> FMT=0
$ cargo doc -p xtask --no-deps   -> DOC_EXIT=0
$ cargo xtask check-size         -> 21 ficheros dentro de presupuesto
$ cargo xtask check-architecture -> 24 crates, 0 ciclos
$ cargo xtask trace              -> 756 AC
```

El suite completo queda pendiente de una máquina con más RAM/disco. **No hay
evidencia de fallo de código**: los errores son de asignación de memoria y de
enlace, y desaparecen al compilar el crate afectado.

## 8. Lo no aplicado, con motivo

| Idea | Por qué no |
|---|---|
| Loop autónomo con scheduler | H4 rechazada: single-writer, sin backlog adapter, Δquality no medido |
| `adversarial-review` cross-model | Requiere dos CLIs y presupuesto; es harness (SWARMIND), no motor |
| Vault de memoria `brainmaxxing` | `AGENTS.md` + `docs/` ya cubren; un segundo protocolo viola SMP9 |
| Feature map de 222 comportamientos | Coste de mantenimiento y drift altos; specs+ACs ya trazan |
| Prosa arquitectónica por LLM | No determinista, no gateable; el mapa cubre la parte estable |

## 9. Riesgos y límites

- **Estructural, no semántico**: `how` cuenta tests y ficheros; no demuestra que
  un test verifique su AC (eso lo cubre `trace`/`contract`, y la revisión humana).
- **Fronteras de spec**: si `boundaries.crates` está mal declarada, el mapa la
  refleja; `check-specs` valida el frontmatter, no la intención.
- **Tamaño**: el baseline es histórico; un fichero que bajó de líneas sigue
  mostrando el presupuesto congelado, no el tamaño actual.

## 10. Conclusión

La aportación de poteto a RuscaDB no es un agente más: es **quitar la excusa
para no verificar y para no orientarse**. Se incorpora la parte que se puede
medir y regenerar (`how`), y se deja fuera la que añadiría un runtime paralelo
sin evidencia de mejora.
