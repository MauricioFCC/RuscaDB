//! Grafo de dependencias del workspace (SPEC-0227).
//!
//! Dos vistas que el gate `check-architecture` compara:
//! - **declarado**: `architecture.toml` (`[crates]`), la fuente de verdad.
//! - **real**: `cargo metadata --no-deps`, las aristas que el compilador ve.
//!
//! Ademas detecta ciclos. `cargo xtask how` usa la vista declarada para
//! explicar el workspace sin inferir aristas.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;
use std::process::Command;

/// Grafo crate -> dependencias internas.
pub(crate) type CrateGraph = BTreeMap<String, BTreeSet<String>>;

/// Lee `[crates]` de `architecture.toml`.
///
/// Args:
///     path: Ruta de `architecture.toml`.
///
/// Returns:
///     Grafo declarado (crates y aristas permitidas).
///
/// Errors:
///     Texto accionable si el fichero no se puede leer, no tiene `[crates]`
///     o una linea no se puede interpretar.
pub(crate) fn parse_architecture(path: &Path) -> Result<CrateGraph, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut declared = BTreeMap::new();
    let mut in_crates = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_crates = trimmed == "[crates]";
            continue;
        }
        if !in_crates || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((name, rest)) = trimmed.split_once('=') else {
            continue;
        };
        let name = name.trim().trim_matches('"').to_string();
        let deps = rest
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .split(',')
            .map(|dep| dep.trim().trim_matches('"').to_string())
            .filter(|dep| !dep.is_empty())
            .collect();
        declared.insert(name, deps);
    }
    if declared.is_empty() {
        return Err("architecture.toml: falta la tabla [crates]".to_string());
    }
    Ok(declared)
}

/// Grafo real del workspace via `cargo metadata --no-deps`.
///
/// Args:
///     root: Raiz del workspace.
///
/// Returns:
///     Grafo crate -> dependencias internas que Cargo resuelve.
///
/// Errors:
///     Texto con el fallo de `cargo metadata` o del JSON.
pub(crate) fn cargo_graph(root: &Path) -> Result<CrateGraph, String> {
    let output = Command::new("cargo")
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|e| format!("metadata JSON: {e}"))?;
    let packages = metadata
        .get("packages")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "metadata sin packages".to_string())?;
    let names: BTreeSet<&str> = packages
        .iter()
        .filter_map(|package| package.get("name").and_then(serde_json::Value::as_str))
        .collect();
    let mut graph = BTreeMap::new();
    for package in packages {
        let Some(name) = package.get("name").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let mut internal = BTreeSet::new();
        if let Some(deps) = package
            .get("dependencies")
            .and_then(serde_json::Value::as_array)
        {
            for dep in deps {
                let Some(dep_name) = dep.get("name").and_then(serde_json::Value::as_str) else {
                    continue;
                };
                let kind = dep.get("kind").and_then(serde_json::Value::as_str);
                if names.contains(dep_name) && matches!(kind, None | Some("build")) {
                    internal.insert(dep_name.to_string());
                }
            }
        }
        graph.insert(name.to_string(), internal);
    }
    Ok(graph)
}

/// Detecta ciclos con DFS tricolor.
///
/// Args:
///     graph: Grafo dirigido crate -> dependencias.
///
/// Returns:
///     Lista de ciclos, cada uno como ruta de crates.
pub(crate) fn find_cycles(graph: &CrateGraph) -> Vec<Vec<String>> {
    let mut color: HashMap<&str, u8> = HashMap::new();
    let mut stack = Vec::new();
    let mut cycles = Vec::new();
    fn visit<'a>(
        node: &'a str,
        graph: &'a CrateGraph,
        color: &mut HashMap<&'a str, u8>,
        stack: &mut Vec<&'a str>,
        cycles: &mut Vec<Vec<String>>,
    ) {
        color.insert(node, 1);
        stack.push(node);
        if let Some(nexts) = graph.get(node) {
            for next in nexts {
                match color.get(next.as_str()).copied().unwrap_or(0) {
                    1 => {
                        let start = stack
                            .iter()
                            .position(|item| *item == next.as_str())
                            .unwrap_or(0);
                        let mut cycle: Vec<String> = stack[start..]
                            .iter()
                            .map(|item| (*item).to_string())
                            .collect();
                        cycle.push(next.clone());
                        cycles.push(cycle);
                    }
                    0 => visit(next, graph, color, stack, cycles),
                    _ => {}
                }
            }
        }
        stack.pop();
        color.insert(node, 2);
    }
    for node in graph.keys() {
        if color.get(node.as_str()).copied().unwrap_or(0) == 0 {
            visit(node, graph, &mut color, &mut stack, &mut cycles);
        }
    }
    cycles
}
