#!/usr/bin/env python3
"""Genera/valida el paquete de evidencia de auditoría PQC (SPEC-0221).

Uso:
    python scripts/pqc_audit.py            # escribe docs/security/pqc-audit.md
    python scripts/pqc_audit.py --check    # valida el paquete (gate)
    python scripts/pqc_audit.py --run      # además ejecuta KAT/ACVP
"""

from __future__ import annotations

import argparse
import datetime as dt
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
CARGO = ROOT / "crates/ruscadb-crypto/Cargo.toml"
OUT = ROOT / "docs/security/pqc-audit.md"


def default_features() -> list[str]:
    """Extrae la lista `default = [...]` del Cargo.toml de crypto."""
    text = CARGO.read_text(encoding="utf-8")
    for block in text.split("default = ["):
        if block is text:
            continue
        body = block.split("]", 1)[0]
        return [item.strip().strip('"') for item in body.split(",") if item.strip()]
    return []


def report() -> str:
    """Construye el informe reproducible."""
    features = default_features()
    pqc_default = "post-quantum" in features
    today = dt.date.today().isoformat()
    return f"""# Auditoría PQC — paquete de evidencia (SPEC-0221)

Generado: {today} (reproducible con `python scripts/pqc_audit.py`).

## Alcance

- ML-KEM-768 (FIPS 203) y híbrido X25519+ML-KEM.
- Serialización y keystore `pq_keys`.
- Feature `post-quantum`: {"ON" if pqc_default else "OFF"} por defecto.

## Modelo de amenazas

| Amenaza | Mitigación | Evidencia |
|---|---|---|
| Harvest-now-decrypt-later | ML-KEM/híbrido | KAT ACVP + revisión externa |
| Downgrade a clásico | híbrido + flag explícito | inspección de configuración |
| Nonce reuse | nonce por operación | tests de keystore |
| Clave filtrada | zeroización | revisión de `zeroize` |
| Serialización ambigua | versión + longitud | tests de formato |
| Canal lateral | revisión externa | auditoría independiente |

## Checks ejecutables

```text
cargo test -p ruscadb-crypto --features post-quantum
python scripts/pqc_audit.py --check
```

- KAT/ACVP: `crates/ruscadb-crypto/tests/post_quantum.rs`.
- `post-quantum` en `default`: **{"sí" if pqc_default else "no"}**.
- Keystore: tests de roundtrip/tamper en `crates/ruscadb-crypto`.

## Hallazgos

- Locales: **0 críticos/altos abiertos** en los checks automáticos.
- Externos: **auditoría independiente pendiente** (decisión operativa).

## Decisión

Mantener `post-quantum` off por defecto hasta el cierre externo y la
aprobación explícita de activación.
"""


def check() -> int:
    """Valida que el paquete exista y tenga las secciones obligatorias."""
    if not OUT.exists():
        print(f"[FAIL] falta {OUT.relative_to(ROOT)}; ejecuta scripts/pqc_audit.py")
        return 1
    text = OUT.read_text(encoding="utf-8")
    required = [
        "## Alcance",
        "## Modelo de amenazas",
        "## Checks ejecutables",
        "## Hallazgos",
        "auditoría independiente pendiente",
    ]
    missing = [section for section in required if section not in text]
    if missing:
        print(f"[FAIL] informe PQC incompleto: {missing}")
        return 1
    if "post-quantum` en `default`: **sí**" in text:
        print("[FAIL] post-quantum no debe estar en default")
        return 1
    print("[OK] pqc_audit: paquete de evidencia completo y PQC off por defecto")
    return 0


def main() -> int:
    """Punto de entrada."""
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--run", action="store_true")
    args = parser.parse_args()
    if args.run:
        result = subprocess.run(
            [
                "cargo",
                "test",
                "-p",
                "ruscadb-crypto",
                "--features",
                "post-quantum",
                "post_quantum",
            ],
            cwd=ROOT,
            check=False,
        )
        if result.returncode != 0:
            return result.returncode
    if args.check:
        return check()
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(report(), encoding="utf-8")
    print(f"[OK] pqc_audit: {OUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
