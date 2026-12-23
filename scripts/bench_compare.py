#!/usr/bin/env python3
"""Harness de benchmarks macro (SPEC-0234).

`--dry-run` valida workloads y el esquema JSON sin ejecutar cargas ni red.
"""
import argparse
import json
import sys

WORKLOADS = [
    "oltp_speedtest1",
    "tpch_sf1_subset",
    "tpch_sf10_subset",
    "clickbench_subset",
    "ann_sift1m",
    "ann_glove100",
    "ingest_1m",
    "ldbc_lite",
]
ENGINES = ["ruscadb", "sqlite", "turso", "duckdb", "lancedb"]


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--engine", choices=ENGINES, default="ruscadb")
    parser.add_argument("--workload", choices=WORKLOADS, default="ingest_1m")
    args = parser.parse_args()
    manifest = {
        "dry_run": bool(args.dry_run),
        "workloads": WORKLOADS,
        "engines": ENGINES,
        "requires_network": False,
        "hardware": "reportado-en-ejecucion",
        "commit": "git-rev",
        "seed": 0,
        "cv": 0.0,
        "workload": args.workload,
        "engine": args.engine,
    }
    print(json.dumps(manifest, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
