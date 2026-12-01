#!/usr/bin/env python3
"""Genera un SBOM CycloneDX desde `cargo metadata` (SPEC-0213).

Se usa en el workflow de release para no depender de `cargo-cyclonedx`.
El inventario incluye todos los paquetes resueltos en `Cargo.lock` con su
versión, licencia declarada y purl Cargo.

Uso:
    python scripts/generate_sbom.py --output sbom/ruscadb-sbom-cyclonedx.json
    python scripts/generate_sbom.py --metadata-json fixture.json --output bom.json
"""

from __future__ import annotations

import argparse
import json
import pathlib
import subprocess
import sys


def load_metadata(root: pathlib.Path, metadata_json: pathlib.Path | None) -> dict:
    """Carga metadata desde un archivo o ejecutando cargo metadata.

    Args:
        root: Raíz del repositorio.
        metadata_json: Archivo de metadata ya generado (tests/fixtures).

    Returns:
        Metadata de Cargo como diccionario.
    """
    if metadata_json is not None:
        return json.loads(metadata_json.read_text(encoding="utf-8"))
    result = subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1"],
        cwd=root,
        check=True,
        capture_output=True,
        text=True,
    )
    return json.loads(result.stdout)


def workspace_version(root: pathlib.Path) -> str:
    """Lee `[workspace.package].version` de Cargo.toml.

    Args:
        root: Raíz del repositorio.

    Returns:
        Versión del workspace o "0.0.0" si no se encuentra.
    """
    text = (root / "Cargo.toml").read_text(encoding="utf-8")
    in_package = False
    for line in text.splitlines():
        stripped = line.strip()
        if stripped == "[workspace.package]":
            in_package = True
            continue
        if in_package and stripped.startswith("["):
            break
        if in_package and stripped.startswith("version"):
            return stripped.split("=", 1)[1].strip().strip('"')
    return "0.0.0"


def build_bom(metadata: dict, version: str) -> dict:
    """Construye el documento CycloneDX 1.5.

    Args:
        metadata: Salida de `cargo metadata`.
        version: Versión de la aplicación.

    Returns:
        Documento CycloneDX serializable.
    """
    components = []
    for package in sorted(
        metadata.get("packages", []),
        key=lambda item: (item.get("name", ""), item.get("version", "")),
    ):
        name = package.get("name")
        package_version = package.get("version")
        if not name or not package_version:
            continue
        component = {
            "type": "library",
            "name": name,
            "version": package_version,
            "purl": f"pkg:cargo/{name}@{package_version}",
        }
        license_text = package.get("license")
        if license_text:
            component["licenses"] = [{"license": {"name": license_text}}]
        components.append(component)
    return {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "component": {
                "type": "application",
                "name": "RuscaDB",
                "version": version,
            }
        },
        "components": components,
    }


def main(argv: list[str] | None = None) -> int:
    """Punto de entrada.

    Args:
        argv: Argumentos CLI.

    Returns:
        Código de salida 0/2.
    """
    parser = argparse.ArgumentParser(description="Genera SBOM CycloneDX de RuscaDB.")
    parser.add_argument(
        "--root", default=str(pathlib.Path(__file__).resolve().parents[1])
    )
    parser.add_argument("--output", required=True)
    parser.add_argument("--metadata-json", default=None)
    parser.add_argument("--version", default=None)
    args = parser.parse_args(argv)

    root = pathlib.Path(args.root).resolve()
    if not root.is_dir():
        print(f"[FAIL] generate_sbom: root inválido: {root}", file=sys.stderr)
        return 2
    metadata_path = pathlib.Path(args.metadata_json) if args.metadata_json else None
    metadata = load_metadata(root, metadata_path)
    version = args.version or workspace_version(root)
    bom = build_bom(metadata, version)
    output = pathlib.Path(args.output)
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(bom, indent=2, sort_keys=True), encoding="utf-8")
    print(f"[OK] sbom: {len(bom['components'])} componentes -> {output}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
