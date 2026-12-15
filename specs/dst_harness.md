---
id: SPEC-0245
feature: dst_harness
status: proposed
maturity: placeholder
owner: reliability-team
appetite_days: 25
boundaries:
  crates: [ruscadb-testkit, xtask]
  files:
    - crates/ruscadb-testkit/src/
    - crates/xtask/src/
    - docs/tla/
    - crates/ruscadb/tests/dst.rs
  out_of_scope: [Antithesis SaaS, Jepsen completo, red real]
fr:
  - { id: FR-0245-01, desc: "scheduler determinista (seed u64) que intercala cliente, fsync, cortes de energia, torn writes, latencias y reloj logico virtual" }
  - { id: FR-0245-02, desc: "disco simulado con fault injection (torn write por sector, reorder de fsync, bit-flips, ENOSPC) y modo disco real para crash-harness" }
  - { id: FR-0245-03, desc: "checker de historias estilo Elle-lite: linealidad de commits ack'd y grafos rw/ww para SI/SSI" }
  - { id: FR-0245-04, desc: "cargo xtask dst --seed N --ops M --faults ... con reproduccion exacta y minimizacion delta-debugging" }
  - { id: FR-0245-05, desc: "corpus sqllogictest subset ejecutado contra RQL con pass-rate publicado y TLA+ del protocolo commit/WAL en docs/tla/" }
nf:
  - { id: NF-0245-01, desc: "10^6 ops por seed sin violaciones; reproduccion bit-exacta por seed; <= 10 min por seed" }
  - { id: NF-0245-02, desc: "sin red; alert-only en nightly hasta 30 dias verdes y luego bloqueante" }
acceptance_criteria:
  - id: AC-0245-01
    given: una seed fija
    when: se ejecuta DST dos veces
    then: la traza es bit-identica (mismo hash)
    test: test_ac_0245_01_determinism
  - id: AC-0245-02
    given: faults tear y reorder de fsync sobre 10^4 commits
    when: termina la simulacion
    then: ningun commit confirmado se pierde
    test: test_ac_0245_02_no_ack_loss
  - id: AC-0245-03
    given: una historia concurrente con c=64
    when: el checker Elle-lite la analiza
    then: cero anomalias no permitidas por el nivel de aislamiento
    test: test_ac_0245_03_elle_lite_si
  - id: AC-0245-04
    given: un fallo encontrado por el scheduler
    when: se ejecuta el minimizador
    then: produce un caso <= 50 operaciones reproducible
    test: test_ac_0245_04_minimizer
  - id: AC-0245-05
    given: el corpus sqllogictest-subset
    when: se ejecuta contra RQL
    then: el pass-rate se publica y las diferencias quedan documentadas
    test: test_ac_0245_05_sqllogictest_subset
exit_criteria:
  - cargo test -p ruscadb --test dst
  - nightly con seeds rotativos
  - cargo xtask trace / contract / audit
---

# SPEC-0245 — Harness de simulación determinista (DST) y verificación de aislamiento

## Contexto

Existen crash-harness (SPEC-0056), loom (SPEC-0118), diferencial (SPEC-0091)
y fuzzing del parser (SPEC-0042), pero no una simulación determinista completa
del sistema con inyección de fallos ni checker de historias. El audit M16
señala DST como estándar de fiabilidad de FoundationDB/TigerBeetle/Turso.

## Propuesta

- `ruscadb-testkit`: scheduler determinista con cola de eventos y reloj
  virtual; `Disk` simulado con capacidad, latencia, fallos y persistencia por
  sectores; seeds reproducibles.
- Checker Elle-lite: reconstruye historias de transacciones y detecta
  ciclos rw/ww (SI/SSI) y commits ack'd perdidos.
- Minimizador delta-debugging sobre la secuencia de operaciones/fallos.
- Corpus sqllogictest (subconjunto SQLite) adaptado a RQL con reporte de
  compatibilidad.
- Especificación TLA+ del protocolo commit/WAL/checkpoint en `docs/tla/`.

## Complejidad

- Por op O(1) en el scheduler; historia O(ops) en memoria.
- Reproducción exacta O(ops) por seed.

## Riesgos

- Explosión de estados: acotar con `preemption_bound` y opciones de fault.
- No sustituye tests deterministas de cada feature: es una capa nightly
  adicional alert-only inicialmente.
