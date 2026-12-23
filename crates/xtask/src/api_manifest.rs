//! `api-manifest`: manifiesto JSON determinista de la API publica (SPEC-0257).
//!
//! Recorre `crates/ruscadb/src/lib.rs` (re-exports y items `pub`), lee las
//! features y version de `Cargo.toml`, e ignora el modulo de tests. El JSON
//! resultante es reproducible byte a byte y ordenado por ruta canonica.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{Value, json};

/// Version del esquema JSON del manifiesto.
pub const SCHEMA_VERSION: u32 = 1;

/// Simbolo publico normalizado del manifiesto.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedSymbol {
    /// Ruta canonica `ruscadb::Nombre`.
    path: String,
    /// Tipo de item (`use`, `struct`, `enum`, `fn`, ...).
    kind: String,
    /// Firma normalizada.
    signature: String,
    /// Features que gatean el simbolo (via `#[cfg(feature = "...")]`).
    features: Vec<String>,
    /// `true` si el item/reexport tiene `#[deprecated]`.
    deprecated: bool,
}

/// Cambio incompatible o relevante detectado entre dos manifiestos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiChange {
    /// Tipo de cambio (`removed`, `signature_changed`, `deprecated`).
    pub kind: String,
    /// Ruta canonica afectada.
    pub path: String,
    /// Detalle accionable.
    pub detail: String,
}

/// Construye el manifiesto JSON del workspace.
///
/// Args:
///     root: Raiz del workspace.
///
/// Returns:
///     Valor JSON con `schema_version`, `crate_version`, `features` y
///     `symbols` ordenados.
///
/// Errors:
///     Mensaje accionable si falta o no se puede leer un artefacto.
pub fn build_manifest(root: &Path) -> Result<Value, String> {
    let version = crate_version(root)?;
    let features = crate_features(root)?;
    let source = fs::read_to_string(root.join("crates/ruscadb/src/lib.rs"))
        .map_err(|error| format!("no se pudo leer crates/ruscadb/src/lib.rs: {error}"))?;
    Ok(manifest_from_source(&source, &version, &features))
}

/// Renderiza el manifiesto como JSON pretty determinista con `\n` final.
///
/// Args:
///     root: Raiz del workspace.
///
/// Returns:
///     Texto JSON reproducible.
///
/// Errors:
///     Las de [`build_manifest`].
pub fn manifest_json(root: &Path) -> Result<String, String> {
    let value = build_manifest(root)?;
    let mut text = serde_json::to_string_pretty(&value)
        .map_err(|error| format!("no se pudo serializar el manifiesto: {error}"))?;
    text.push('\n');
    Ok(text)
}

/// Construye el manifiesto desde una fuente `lib.rs` y metadatos dados.
///
/// Args:
///     source: Contenido de `lib.rs`.
///     version: Version de la crate.
///     features: Features declaradas.
///
/// Returns:
///     Valor JSON determinista.
fn manifest_from_source(source: &str, version: &str, features: &[String]) -> Value {
    let symbols = parse_symbols(source);
    let symbols_json: Vec<Value> = symbols
        .into_iter()
        .map(|symbol| {
            json!({
                "path": symbol.path,
                "kind": symbol.kind,
                "signature": symbol.signature,
                "features": symbol.features,
                "deprecated": symbol.deprecated,
            })
        })
        .collect();
    json!({
        "schema_version": SCHEMA_VERSION,
        "crate_version": version,
        "features": features,
        "symbols": symbols_json,
    })
}

/// Extrae la version de la crate (`[package]` o `[workspace.package]`).
fn crate_version(root: &Path) -> Result<String, String> {
    let manifest = fs::read_to_string(root.join("crates/ruscadb/Cargo.toml"))
        .map_err(|error| format!("no se pudo leer crates/ruscadb/Cargo.toml: {error}"))?;
    if let Some(version) = version_from_section(&manifest, "[package]") {
        return Ok(version);
    }
    let workspace = fs::read_to_string(root.join("Cargo.toml"))
        .map_err(|error| format!("no se pudo leer Cargo.toml: {error}"))?;
    version_from_section(&workspace, "[workspace.package]")
        .ok_or_else(|| "no se encontro version de crate/workspace".to_string())
}

/// Busca `version = "..."` dentro de una seccion TOML `[section]`.
fn version_from_section(text: &str, section: &str) -> Option<String> {
    let mut inside = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            inside = trimmed == section;
            continue;
        }
        if inside
            && trimmed.starts_with("version")
            && let Some(value) = quoted_value(trimmed)
        {
            return Some(value);
        }
    }
    None
}

/// Extrae el primer valor entre comillas de una linea `clave = "valor"`.
fn quoted_value(line: &str) -> Option<String> {
    let start = line.find('"')? + 1;
    let end = line[start..].find('"')? + start;
    Some(line[start..end].to_string())
}

/// Lee las features declaradas en `[features]` de `crates/ruscadb/Cargo.toml`.
fn crate_features(root: &Path) -> Result<Vec<String>, String> {
    let manifest = fs::read_to_string(root.join("crates/ruscadb/Cargo.toml"))
        .map_err(|error| format!("no se pudo leer crates/ruscadb/Cargo.toml: {error}"))?;
    let mut in_features = false;
    let mut names = BTreeSet::new();
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_features = trimmed == "[features]";
            continue;
        }
        if !in_features || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((name, _)) = trimmed.split_once('=') {
            let name = name.trim();
            if !name.is_empty() {
                names.insert(name.to_string());
            }
        }
    }
    Ok(names.into_iter().collect())
}

/// Extrae las features referenciadas en atributos `cfg` pendientes.
fn cfg_features(attrs: &[String]) -> Vec<String> {
    let mut names = BTreeSet::new();
    for attr in attrs {
        let mut rest = attr.as_str();
        while let Some(position) = rest.find("feature") {
            rest = &rest[position + "feature".len()..];
            let trimmed = rest.trim_start();
            let Some(after_eq) = trimmed.strip_prefix('=') else {
                continue;
            };
            let after_eq = after_eq.trim_start();
            let Some(after_quote) = after_eq.strip_prefix('"') else {
                continue;
            };
            let Some(end) = after_quote.find('"') else {
                break;
            };
            names.insert(after_quote[..end].to_string());
            rest = &after_quote[end + 1..];
        }
    }
    names.into_iter().collect()
}

/// `true` si la linea esta vacia o es un comentario `//`.
fn is_ignored_line(line: &str) -> bool {
    line.is_empty() || line.starts_with("//")
}

/// Parsea los items publicos de `lib.rs` (ignorando comentarios y `#[cfg(test)]`).
fn parse_symbols(source: &str) -> Vec<ParsedSymbol> {
    let mut symbols: BTreeMap<String, ParsedSymbol> = BTreeMap::new();
    let mut attrs: Vec<String> = Vec::new();
    let mut pending_use: Option<String> = None;
    for raw_line in source.lines() {
        let line = raw_line.trim();
        if let Some(buffer) = pending_use.as_mut() {
            buffer.push(' ');
            buffer.push_str(line);
            if line.contains(';') {
                let complete = pending_use.take().unwrap_or_default();
                finish_use(&complete, &attrs, &mut symbols);
                attrs.clear();
            }
            continue;
        }
        if is_ignored_line(line) {
            continue;
        }
        if line == "#[cfg(test)]" {
            break;
        }
        if line.starts_with("#[") {
            attrs.push(line.to_string());
            continue;
        }
        if line.starts_with("pub use ") {
            if line.contains(';') {
                finish_use(line, &attrs, &mut symbols);
                attrs.clear();
            } else {
                pending_use = Some(line.to_string());
            }
            continue;
        }
        if let Some((keyword, name)) = parse_pub_item(line) {
            let features = cfg_features(&attrs);
            let deprecated = attrs.iter().any(|attr| attr.contains("deprecated"));
            let signature = normalize_signature(line);
            symbols.insert(
                format!("ruscadb::{name}"),
                ParsedSymbol {
                    path: format!("ruscadb::{name}"),
                    kind: keyword,
                    signature,
                    features,
                    deprecated,
                },
            );
        }
        attrs.clear();
    }
    symbols.into_values().collect()
}

/// Normaliza espacios de una firma para comparacion determinista.
fn normalize_signature(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Reconoce un item publico simple y devuelve `(kind, nombre)`.
fn parse_pub_item(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix("pub ")?;
    let keywords = [
        ("struct", "struct"),
        ("enum", "enum"),
        ("fn", "fn"),
        ("const", "const"),
        ("type", "type"),
        ("trait", "trait"),
        ("mod", "mod"),
    ];
    for (keyword, kind) in keywords {
        if let Some(tail) = rest.strip_prefix(keyword) {
            if !tail.starts_with(char::is_whitespace) {
                continue;
            }
            let name = tail
                .trim_start()
                .split(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
                .next()
                .unwrap_or_default();
            if !name.is_empty() {
                return Some((kind.to_string(), name.to_string()));
            }
        }
    }
    None
}

/// Procesa una sentencia `pub use ...;` completa y registra sus simbolos.
fn finish_use(statement: &str, attrs: &[String], symbols: &mut BTreeMap<String, ParsedSymbol>) {
    let normalized = normalize_signature(statement.trim().trim_end_matches(';'));
    let Some(rest) = normalized.strip_prefix("pub use ") else {
        return;
    };
    let features = cfg_features(attrs);
    let deprecated = attrs.iter().any(|attr| attr.contains("deprecated"));
    let (prefix, items): (String, Vec<String>) = if let Some(open) = rest.find('{') {
        let Some(close) = rest.rfind('}') else {
            return;
        };
        let prefix = rest[..open].trim_end_matches("::").to_string();
        let items = rest[open + 1..close]
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect();
        (prefix, items)
    } else {
        (String::new(), vec![rest.to_string()])
    };
    for item in items {
        let (original, exported) = if let Some(index) = item.find(" as ") {
            (
                item[..index].trim().to_string(),
                item[index + 4..].trim().to_string(),
            )
        } else {
            let name = item.rsplit("::").next().unwrap_or(&item).trim().to_string();
            (item.clone(), name)
        };
        if exported.is_empty() {
            continue;
        }
        let mut signature = if prefix.is_empty() {
            format!("pub use {original}")
        } else {
            format!("pub use {prefix}::{original}")
        };
        if original != exported {
            signature.push_str(&format!(" as {exported}"));
        }
        let path = format!("ruscadb::{exported}");
        symbols.insert(
            path.clone(),
            ParsedSymbol {
                path,
                kind: "use".to_string(),
                signature,
                features: features.clone(),
                deprecated,
            },
        );
    }
}

/// Extrae los simbolos de un manifiesto como mapa `ruta -> (kind, signature, deprecated)`.
fn manifest_symbols(value: &Value) -> BTreeMap<String, (String, String, bool)> {
    let mut map = BTreeMap::new();
    for symbol in value
        .get("symbols")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(path) = symbol.get("path").and_then(Value::as_str) else {
            continue;
        };
        let kind = symbol
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let signature = symbol
            .get("signature")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let deprecated = symbol
            .get("deprecated")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        map.insert(path.to_string(), (kind, signature, deprecated));
    }
    map
}

/// Compara un manifiesto baseline con el actual y devuelve los cambios.
///
/// Args:
///     baseline: Manifiesto versionado de referencia.
///     current: Manifiesto generado en la rama actual.
///
/// Returns:
///     Cambios ordenados por `(path, kind)`; vacio si son compatibles.
pub fn compare_manifests(baseline: &Value, current: &Value) -> Vec<ApiChange> {
    let base = manifest_symbols(baseline);
    let actual = manifest_symbols(current);
    let mut changes = Vec::new();
    for (path, (kind, signature, deprecated)) in &base {
        match actual.get(path) {
            None => changes.push(ApiChange {
                kind: "removed".to_string(),
                path: path.clone(),
                detail: format!("simbolo publico retirado ({signature})"),
            }),
            Some((new_kind, new_signature, new_deprecated)) => {
                if kind != new_kind || signature != new_signature {
                    changes.push(ApiChange {
                        kind: "signature_changed".to_string(),
                        path: path.clone(),
                        detail: format!(
                            "firma '{signature}' -> '{new_signature}' (kind {kind} -> {new_kind})"
                        ),
                    });
                }
                if !deprecated && *new_deprecated {
                    changes.push(ApiChange {
                        kind: "deprecated".to_string(),
                        path: path.clone(),
                        detail: "simbolo publico marcado como deprecado".to_string(),
                    });
                }
            }
        }
    }
    changes.sort_by(|left, right| {
        (left.path.as_str(), left.kind.as_str()).cmp(&(right.path.as_str(), right.kind.as_str()))
    });
    changes
}

/// `true` si no hay cambios que rompan compatibilidad/deprecacion.
///
/// Args:
///     changes: Cambios detectados por [`compare_manifests`].
///
/// Returns:
///     `true` si la lista esta vacia.
pub fn is_compatible(changes: &[ApiChange]) -> bool {
    changes.is_empty()
}

/// Ejecuta `cargo xtask api-manifest [--json] [--check <baseline.json>]`.
///
/// Args:
///     args: Argumentos tras el subcomando.
///
/// Returns:
///     Codigo de salida (`0` ok, `1` incompatible, `2` uso/error).
pub fn run(args: Vec<String>) -> ExitCode {
    let (json_output, check) = match parse_run_args(&args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    let Some(root) = crate::workspace_root() else {
        eprintln!("[FAIL] xtask api-manifest: no se pudo determinar la raiz del workspace");
        return ExitCode::from(2);
    };
    let current = match build_manifest(&root) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("[FAIL] xtask api-manifest: {error}");
            return ExitCode::from(2);
        }
    };
    if let Some(path) = check {
        return check_baseline(&path, &current, json_output);
    }
    print_manifest_summary(&root, &current, json_output)
}

/// Parsea `--json` y `--check <baseline.json>` de `api-manifest`.
fn parse_run_args(args: &[String]) -> Result<(bool, Option<PathBuf>), String> {
    const USAGE: &str = "uso: cargo xtask api-manifest [--json] [--check <baseline.json>]";
    let mut json_output = false;
    let mut check = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--json" => json_output = true,
            "--check" => {
                index += 1;
                let path = args.get(index).ok_or_else(|| USAGE.to_string())?;
                check = Some(PathBuf::from(path));
            }
            other => return Err(format!("{USAGE} (argumento desconocido: {other})")),
        }
        index += 1;
    }
    Ok((json_output, check))
}

/// Compara el manifiesto actual contra el baseline y devuelve el codigo C.
fn check_baseline(path: &Path, current: &Value, json_output: bool) -> ExitCode {
    let baseline_text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            eprintln!(
                "[FAIL] xtask api-manifest: no se pudo leer {}: {error}",
                path.display()
            );
            return ExitCode::from(2);
        }
    };
    let baseline: Value = match serde_json::from_str(&baseline_text) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("[FAIL] xtask api-manifest: baseline invalido: {error}");
            return ExitCode::from(2);
        }
    };
    let changes = compare_manifests(&baseline, current);
    let compatible = is_compatible(&changes);
    if json_output {
        let report = changes_report(&changes, compatible);
        match serde_json::to_string_pretty(&report) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("[FAIL] xtask api-manifest: {error}");
                return ExitCode::from(2);
            }
        }
    } else if compatible {
        println!("[OK] api-manifest: API compatible con el baseline");
    } else {
        println!("[FAIL] api-manifest: {} cambios detectados", changes.len());
        for change in &changes {
            println!("  - [{}] {}: {}", change.kind, change.path, change.detail);
        }
    }
    if compatible {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Construye el reporte JSON de compatibilidad con el baseline.
fn changes_report(changes: &[ApiChange], compatible: bool) -> Value {
    json!({
        "compatible": compatible,
        "changes": changes
            .iter()
            .map(|change| json!({
                "kind": change.kind,
                "path": change.path,
                "detail": change.detail,
            }))
            .collect::<Vec<_>>(),
    })
}

/// Imprime el manifiesto JSON o un resumen legible.
fn print_manifest_summary(root: &Path, current: &Value, json_output: bool) -> ExitCode {
    if json_output {
        return match manifest_json(root) {
            Ok(text) => {
                print!("{text}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("[FAIL] xtask api-manifest: {error}");
                ExitCode::from(2)
            }
        };
    }
    let symbols = current
        .get("symbols")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let features = current
        .get("features")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    println!(
        "api-manifest: {symbols} simbolos publicos, {features} features, schema v{SCHEMA_VERSION} (usa --json para el manifiesto)"
    );
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC-0257-01: dos ejecuciones producen el mismo JSON con id, version,
    /// features y simbolos ordenados por ruta canonica.
    #[test]
    // @spec AC-0257-01
    fn test_ac_0257_01_manifest_deterministic() {
        let root = crate::workspace_root().expect("raiz del workspace");
        let first = manifest_json(&root).expect("primer manifiesto");
        let second = manifest_json(&root).expect("segundo manifiesto");
        assert_eq!(
            first, second,
            "el manifiesto debe ser reproducible byte a byte"
        );
        let value: Value = serde_json::from_str(&first).expect("JSON valido");
        assert_eq!(
            value["schema_version"].as_u64(),
            Some(u64::from(SCHEMA_VERSION))
        );
        assert!(
            value["crate_version"]
                .as_str()
                .is_some_and(|version| !version.is_empty()),
            "crate_version no vacia"
        );
        let features = value["features"].as_array().expect("features array");
        assert!(
            features
                .iter()
                .any(|item| item.as_str() == Some("arrow-columnar")),
            "deben aparecer las features declaradas"
        );
        let symbols = value["symbols"].as_array().expect("symbols array");
        assert!(symbols.len() > 50, "la API publica debe listar simbolos");
        assert!(
            symbols
                .iter()
                .any(|symbol| symbol["path"].as_str() == Some("ruscadb::Database")),
            "Database debe figurar con ruta canonica"
        );
        let paths: Vec<&str> = symbols
            .iter()
            .filter_map(|symbol| symbol["path"].as_str())
            .collect();
        assert!(
            paths.windows(2).all(|window| window[0] <= window[1]),
            "los simbolos deben estar ordenados por ruta canonica"
        );
    }

    /// AC-0257-02: deprecar, retirar o cambiar firma se reporta y el gate falla.
    #[test]
    // @spec AC-0257-02
    fn test_ac_0257_02_manifest_detects_changes() {
        let baseline_source = "pub use demo::Alpha;\npub use demo::Beta;\n#[cfg(feature = \"demo\")]\npub fn gamma() {}\n";
        let current_source = "#[deprecated(note = \"old\")]\npub use demo::Alpha;\n#[cfg(feature = \"demo\")]\npub fn gamma(x: i64) {}\n";
        let features = vec!["demo".to_string()];
        let baseline = manifest_from_source(baseline_source, "1.0.0", &features);
        let current = manifest_from_source(current_source, "1.1.0", &features);
        let alpha = current["symbols"]
            .as_array()
            .expect("symbols")
            .iter()
            .find(|symbol| symbol["path"].as_str() == Some("ruscadb::Alpha"))
            .expect("Alpha presente");
        assert_eq!(alpha["deprecated"].as_bool(), Some(true));
        let changes = compare_manifests(&baseline, &current);
        assert!(
            changes
                .iter()
                .any(|change| change.kind == "deprecated" && change.path == "ruscadb::Alpha"),
            "debe reportar la deprecacion: {changes:?}"
        );
        assert!(
            changes
                .iter()
                .any(|change| change.kind == "removed" && change.path == "ruscadb::Beta"),
            "debe reportar el simbolo retirado: {changes:?}"
        );
        assert!(
            changes.iter().any(|change| {
                change.kind == "signature_changed" && change.path == "ruscadb::gamma"
            }),
            "debe reportar el cambio de firma: {changes:?}"
        );
        assert!(
            !is_compatible(&changes),
            "el gate de compatibilidad debe fallar"
        );
        let same = manifest_from_source(baseline_source, "1.0.0", &features);
        assert!(
            is_compatible(&compare_manifests(&baseline, &same)),
            "sin cambios el gate debe pasar"
        );
    }
}
