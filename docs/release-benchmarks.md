# Benchmarks de release — KNN

> Medición sintética de referencia (2026-11-06, top-5, índice HNSW del motor).
> Reproducción: `SWARMIND/scripts/bench_ruscadb_search.py`.
> Los valores son de hardware de referencia; no son un gate determinista.

| Estrategia | recall@5 | p50 (ms) |
|---|---:|---:|
| exact | 1.000 | ~0.0 |
| binary oversample=1 | 0.680 | 0.32 |
| binary oversample=4 | 1.000 | 0.53 |
| quantized | 1.000 | 0.27 |
| filtered (ACORN) | 1.000 | 1.12 |

## Lectura

- No bajar a 1 bit sin oversample/rescore: recall cae a 0.68.
- `quantized` mantiene recall con latencia ~0.27 ms.
- `filtered` paga ~1.1 ms por el filtro y conserva recall.

## Cómo reproducir

```bash
python SWARMIND/scripts/bench_ruscadb_search.py
```

El script mide exact/binary/quantized/filtered sobre el mismo corpus y emite
recall@5 y p50; adjuntar el JSON de salida al release.
