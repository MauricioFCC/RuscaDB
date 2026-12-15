# Fuzzing continuo (SPEC-0250)

- Corpus versionado para el parser RQL y el recovery del WAL.
- Jobs nightly con sanitizers y OSS-Fuzz-compatible harness (`fuzz/`).
- Cada hallazgo se minimiza y se convierte en test de regresión en `crates/`.
