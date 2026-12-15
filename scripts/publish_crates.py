#!/usr/bin/env python3
"""Publica los crates del workspace en orden topologico (SPEC-0233).

Uso:
    python scripts/publish_crates.py --dry-run
    python scripts/publish_crates.py --execute

Sin `--execute` solo imprime el plan. `cargo publish --locked --dry-run` se
usa para validar cada paquete antes de publicar.
"""
import argparse
import subprocess
import sys
from pathlib import Path

ORDER = [
    "ruscadb-core",
    "ruscadb-storage",
    "ruscadb-crypto",
    "ruscadb-wal",
    "ruscadb-txn",
    "ruscadb-query",
    "ruscadb-vector",
    "ruscadb-graph",
    "ruscadb-fts",
    "ruscadb-ai",
    "ruscadb-btree",
    "ruscadb-fvs",
    "ruscadb-ts",
    "ruscadb-multimodal",
    "ruscadb",
    "ruscadb-cli",
]


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--dry-run", action="store_true", default=True)
    parser.add_argument("--execute", action="store_true")
    args = parser.parse_args()
    root = Path(__file__).resolve().parent.parent
    for crate in ORDER:
        if not (root / "crates" / crate / "Cargo.toml").exists():
            print(f"publish: crate ausente {crate}", file=sys.stderr)
            return 1
        cmd = ["cargo", "publish", "--locked", "-p", crate]
        if not args.execute or args.dry_run:
            cmd.append("--dry-run")
        print(" ".join(cmd))
        if args.execute:
            subprocess.run(cmd, cwd=root, check=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
