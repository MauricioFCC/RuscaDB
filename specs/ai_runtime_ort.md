---
id: SPEC-0240
feature: ai_runtime_ort
status: proposed
maturity: placeholder
owner: ai-team
appetite_days: 12
boundaries:
  crates: [ruscadb-ai, ruscadb, xtask]
  files:
    - crates/ruscadb/src/onnx.rs
    - crates/ruscadb-ai/src/
    - crates/ruscadb/tests/ai_runtime.rs
  out_of_scope: [entrenamiento, GPU CUDA, modelos gigantes en repo]
fr:
  - { id: FR-0240-01, desc: "feature ort opcional para ejecutar modelos ONNX transformer reales con fallback a MLP puro" }
  - { id: FR-0240-02, desc: "embeddings transformer y cross-encoder reranker con contrato de modelo (entrada/salida/int8)" }
  - { id: FR-0240-03, desc: "carga perezosa y cache de sesiones con presupuesto de memoria; modelos solo desde path local" }
nf:
  - { id: NF-0240-01, desc: "0 dependencias en build por defecto; sin red; sin subida de datos a terceros" }
  - { id: NF-0240-02, desc: "determinismo por seed/top_k y errores tipados si falta runtime o modelo" }
acceptance_criteria:
  - id: AC-0240-01
    given: feature ort activada con un modelo transformer de fixtures
    when: se generan embeddings
    then: shape y norma coinciden con el golden versionado
    test: test_ac_0240_01_ort_embeddings_golden
  - id: AC-0240-02
    given: dos documentos con consulta
    when: se ejecuta cross-encoder reranker
    then: reordena segun score golden y expone score al planner
    test: test_ac_0240_02_cross_encoder_rerank
  - id: AC-0240-03
    given: un modelo int8 y otro ausente
    when: se carga
    then: el int8 produce resultados dentro de tolerancia; el ausente da error tipado sin panic
    test: test_ac_0240_03_int8_and_missing_model
exit_criteria:
  - cargo test -p ruscadb --all-features --test ai_runtime
  - bench embeddings contra baseline CPU
  - cargo xtask trace / contract / audit
---

# SPEC-0240 — Runtime de IA real (`ort`): transformers y reranker

## Contexto

`SPEC-0111` (onnx_inference) solo expone un MLP 2 capas en Rust puro;
`SPEC-0083` cubre embeddings estáticos model2vec y `SPEC-0072` un reranker
diferido sin modelo ONNX. El audit M11 pide un runtime real (`ort`) detrás de
feature, con cuantización int8/GGUF y reranker funcional.

## Propuesta

- Feature `ort` en `ruscadb-ai`/`ruscadb` (off por defecto) con backend ONNX
  Runtime; fallback determinista al MLP actual si no está activo.
- Contrato de modelo: metadata (input/output names, dims), tokenizer
  asociado, cuantización int8/GGUF opcional; modelos referenciados por path
  local (nunca descargados en runtime).
- `Embedder` transformer + `CrossEncoderReranker` consumidos por
  `hybrid_retrieval` y búsquedas KNN.

## Complejidad

- Inferencia O(longitud²) para transformer; batching configurable.
- Cache de sesiones O(modelos cargados) con LRU y presupuesto de memoria.

## Riesgos

- Tamaño del binario y compatibilidad de `ort` por plataforma: features
  opcionales y CI matrix.
- Golden de modelos para tests: fixtures pequeños versionados con hash.

## Fuera de alcance

Entrenamiento, GPU CUDA y distribución de modelos dentro del repositorio.
