#!/usr/bin/env python3
"""Valida la checklist de release sin red ni compilar (SPEC-0213).

Comprueba versión/changelog, checklist, workflow de release, instaladores,
símbolos del C-ABI, wrappers, docs de benchmarks/MCP/blobs y estado de assets.

Uso:
    python scripts/check_release_checklist.py --dry-run
    python scripts/check_release_checklist.py --dry-run --json

Salidas:
    0 checklist completa; 1 incidencias; 2 root inválido.
"""

from __future__ import annotations

import argparse
import json
import pathlib
import re
import sys

TARGETS = [
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
    "x86_64-pc-windows-msvc",
    "aarch64-pc-windows-msvc",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
]
ABI_SYMBOLS = [
    "ruscadb_prepare",
    "ruscadb_execute_prepared",
    "ruscadb_prepare_free",
    "ruscadb_search_quantized",
    "ruscadb_search_filtered",
    "ruscadb_version",
    "ruscadb_capabilities",
]
CHECKLIST_SECTIONS = [
    "## 1. Versión y changelog",
    "## 2. Calidad y gates",
    "## 3. C-ABI y bindings",
    "## 4. Benchmarks publicados",
    "## 5. Empaquetado y publicación",
    "## 6. Post-release",
]


def _read(path: pathlib.Path, issues: list[str]) -> str:
    """Lee un archivo y registra una incidencia si falta."""
    if not path.exists():
        issues.append(f"falta {path.name}")
        return ""
    return path.read_text(encoding="utf-8")


def check(root: pathlib.Path) -> list[str]:
    """Devuelve las incidencias de la checklist de release.

    Args:
        root: Raíz del repositorio.

    Returns:
        Lista de incidencias legibles (vacía si todo está listo).
    """
    issues: list[str] = []
    cargo = _read(root / "Cargo.toml", issues)
    version_match = re.search(
        r"\[workspace\.package\][\s\S]*?version\s*=\s*\"([^\"]+)\"", cargo
    )
    version = version_match.group(1) if version_match else "?"
    if not version_match:
        issues.append("Cargo.toml sin [workspace.package].version")

    changelog = _read(root / "CHANGELOG.md", issues)
    if version_match and f"## [{version}]" not in changelog:
        issues.append(f"CHANGELOG.md sin sección ## [{version}]")

    checklist = _read(root / "docs" / "release-checklist.md", issues)
    for section in CHECKLIST_SECTIONS:
        if section not in checklist:
            issues.append(f"release-checklist.md sin '{section}'")

    workflow = _read(root / ".github" / "workflows" / "release.yml", issues)
    declared = set(re.findall(r"^\s*-\s*target:\s*(\S+)", workflow, re.M))
    if declared != set(TARGETS):
        issues.append("release.yml no declara los 8 targets")
    if "ruscadb-${{ matrix.target }}.tar.gz" not in workflow:
        issues.append("release.yml no empaqueta .tar.gz")
    if "ruscadb-${{ matrix.target }}.sha256" not in workflow:
        issues.append("release.yml no publica .sha256")
    if "cyclonedx" not in workflow.lower() and "SBOM" not in workflow:
        issues.append("release.yml sin SBOM")
    if "ruscadb-sbom-cyclonedx.json" not in workflow:
        issues.append("release.yml no adjunta el SBOM al release")

    for installer in ("install.sh", "install.ps1"):
        text = _read(root / "scripts" / installer, issues)
        for needle in (
            "releases/latest",
            "releases/download",
            "cargo install --git",
            "ruscadb-cli --locked",
        ):
            if needle not in text:
                issues.append(f"{installer} sin '{needle}'")

    for doc in ("README.md", "docs/instalacion.md"):
        text = _read(root / doc, issues)
        for needle in ("cargo install --git", "--dry-run", "404"):
            if needle not in text:
                issues.append(f"{doc} sin '{needle}'")

    ffi = _read(root / "crates" / "ruscadb-ffi" / "src" / "lib.rs", issues)
    for symbol in ABI_SYMBOLS:
        if f"fn {symbol}" not in ffi:
            issues.append(f"C-ABI sin {symbol}")

    python_binding = _read(root / "bindings" / "python" / "ruscadb.py", issues)
    for needle in ("ruscadb_prepare", "ruscadb_execute_prepared", "def prepare("):
        if needle not in python_binding:
            issues.append(f"binding Python sin '{needle}'")
    for needle in ("def search_quantized(", "def search_filtered("):
        if needle not in python_binding:
            issues.append(f"binding Python sin '{needle}'")
    node_binding = _read(root / "bindings" / "node" / "ruscadb.js", issues)
    for needle in ("ruscadb_prepare", "executePrepared", "prepareFree"):
        if needle not in node_binding:
            issues.append(f"binding Node sin '{needle}'")

    funcionalidades = _read(
        root / "docs" / "RuscaDB-funcionalidades.md", issues
    )
    for needle in (
        "ruscadb_search_quantized",
        "ruscadb_search_filtered",
        "get_range",
        "buffer pool",
    ):
        if needle not in funcionalidades:
            issues.append(f"funcionalidades sin '{needle}'")

    instalacion = _read(root / "docs" / "instalacion.md", issues)
    if "ruscadb mcp --db" not in instalacion:
        issues.append("instalacion.md sin 'ruscadb mcp --db'")

    benchmarks = _read(root / "docs" / "release-benchmarks.md", issues)
    for needle in ("recall@5", "p50", "quantized", "filtered"):
        if needle not in benchmarks:
            issues.append(f"release-benchmarks.md sin '{needle}'")

    assets = root / "scripts" / "check_release_assets.py"
    if not assets.exists():
        issues.append("falta scripts/check_release_assets.py")
    sbom_script = root / "scripts" / "generate_sbom.py"
    if not sbom_script.exists():
        issues.append("falta scripts/generate_sbom.py")
    elif "generate_sbom.py" not in workflow:
        issues.append("release.yml no usa scripts/generate_sbom.py")
    return issues


def main(argv: list[str] | None = None) -> int:
    """Punto de entrada de la checklist.

    Args:
        argv: Argumentos CLI.

    Returns:
        Código de salida 0/1/2.
    """
    parser = argparse.ArgumentParser(
        description="Valida la checklist de release (offline)."
    )
    parser.add_argument(
        "--root", default=str(pathlib.Path(__file__).resolve().parents[1])
    )
    parser.add_argument("--dry-run", action="store_true", default=True)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    root = pathlib.Path(args.root).resolve()
    if not root.is_dir():
        print(f"[FAIL] check_release_checklist: root inválido: {root}", file=sys.stderr)
        return 2
    issues = check(root)
    report = {
        "ok": not issues,
        "issues": issues,
        "dry_run": True,
        "operational": ["crear y pushear tag v*", "publicar assets y SBOM"],
    }
    if args.json:
        print(json.dumps(report, sort_keys=True))
    elif issues:
        print(f"[FAIL] release-checklist: {len(issues)} incidencias:", file=sys.stderr)
        for issue in issues:
            print(f"  - {issue}", file=sys.stderr)
    else:
        print(
            "[OK] release-checklist: version/changelog, gates, ABI, bindings, "
            "benchmarks, assets e instaladores (dry-run)"
        )
    return 0 if not issues else 1


if __name__ == "__main__":
    raise SystemExit(main())
