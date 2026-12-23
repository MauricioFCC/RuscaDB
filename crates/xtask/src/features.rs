//! Guard de coherencia del manifiesto de features (SPEC-0262).
//!
//! Compara `FEATURES` de `crates/ruscadb/src/features.rs` con las claves
//! publicas de `[features]` de `crates/ruscadb/Cargo.toml` sin compilar:
//! detecta features ausentes/sobrantes o duplicadas y referencias `default` o
//! implicaciones a features inexistentes.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// Verifica el manifiesto `FEATURES` contra `[features]` de `ruscadb`.
///
/// Args:
///     root: Raiz del workspace.
///
/// Returns:
///     `Ok(())` si manifiesto, `default` e implicaciones son coherentes.
///
/// Errors:
///     Texto accionable con cada drift detectado.
pub(crate) fn check_features(root: &Path) -> Result<(), String> {
    let manifest_path = root.join("crates/ruscadb/Cargo.toml");
    let manifest = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let declared =
        parse_features_section(&manifest).map_err(|e| format!("crates/ruscadb/Cargo.toml: {e}"))?;
    let features_path = root.join("crates/ruscadb/src/features.rs");
    let source = fs::read_to_string(&features_path)
        .map_err(|e| format!("{}: {e}", features_path.display()))?;
    let const_list = parse_features_const(&source)
        .map_err(|e| format!("crates/ruscadb/src/features.rs: {e}"))?;

    let (declared_public, errors) = validate_manifest(&declared, &const_list);
    if errors.is_empty() {
        println!(
            "[OK] check_features: {} features publicas; FEATURES, default e implicaciones coherentes.",
            declared_public.len()
        );
        Ok(())
    } else {
        Err(errors.join("\n  - "))
    }
}

/// Valida duplicados, cobertura de `FEATURES` y referencias del manifiesto.
fn validate_manifest(
    declared: &BTreeMap<String, Vec<String>>,
    const_list: &[String],
) -> (BTreeSet<String>, Vec<String>) {
    let mut errors = validate_const_list(const_list);
    let declared_public: BTreeSet<String> = declared
        .keys()
        .filter(|name| *name != "default")
        .cloned()
        .collect();
    let mut const_set = BTreeSet::new();
    for feature in const_list {
        const_set.insert(feature.clone());
    }
    for feature in declared_public.difference(&const_set) {
        errors.push(format!(
            "feature '{feature}' declarada en Cargo.toml pero ausente en FEATURES"
        ));
    }
    for feature in const_set.difference(&declared_public) {
        errors.push(format!(
            "feature '{feature}' en FEATURES sin declarar en [features]"
        ));
    }
    errors.extend(validate_references(declared));
    (declared_public, errors)
}

/// Detecta features duplicadas en la constante `FEATURES`.
fn validate_const_list(const_list: &[String]) -> Vec<String> {
    let mut errors = Vec::new();
    let mut seen = BTreeSet::new();
    for feature in const_list {
        if !seen.insert(feature) {
            errors.push(format!("feature '{feature}' duplicada en FEATURES"));
        }
    }
    errors
}

/// Valida que `default` e implicaciones apunten a features declaradas.
fn validate_references(declared: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let mut errors = Vec::new();
    for (name, values) in declared {
        for value in values {
            if value.contains(':') || value.contains('/') || declared.contains_key(value) {
                continue;
            }
            if name == "default" {
                errors.push(format!(
                    "default referencia la feature inexistente '{value}'"
                ));
            } else {
                errors.push(format!(
                    "feature '{name}' implica '{value}' que no existe en [features]"
                ));
            }
        }
    }
    errors
}

/// Parsea `[features]` de un `Cargo.toml` simple como `nombre -> lista`.
///
/// Args:
///     manifest: Contenido de `Cargo.toml`.
///
/// Returns:
///     Mapa ordenado con `default` incluido si existe.
///
/// Errors:
///     Texto accionable si falta la seccion o una linea es invalida/duplicada.
fn parse_features_section(manifest: &str) -> Result<BTreeMap<String, Vec<String>>, String> {
    let lines: Vec<&str> = manifest.lines().collect();
    let mut features = BTreeMap::new();
    let mut in_features = false;
    let mut found_section = false;
    let mut index = 0;
    while index < lines.len() {
        let line = strip_inline_comment(lines[index]);
        if line.is_empty() {
            index += 1;
            continue;
        }
        if line.starts_with('[') {
            in_features = line == "[features]";
            found_section |= in_features;
            index += 1;
            continue;
        }
        if in_features {
            let line_number = index + 1;
            let (name, values) = parse_feature_entry(&lines, &mut index, line_number)?;
            if features.insert(name.clone(), values).is_some() {
                return Err(format!("feature '{name}' duplicada en [features]"));
            }
        }
        index += 1;
    }
    if !found_section {
        return Err("falta la seccion [features]".to_string());
    }
    Ok(features)
}

/// Parsea una entrada `nombre = [..]`, acumulando lineas si la lista es multilinea.
fn parse_feature_entry(
    lines: &[&str],
    index: &mut usize,
    line_number: usize,
) -> Result<(String, Vec<String>), String> {
    let line = strip_inline_comment(lines[*index]);
    let Some((name, value_start)) = line.split_once('=') else {
        return Err(format!("linea {line_number}: se esperaba 'nombre = [..]'"));
    };
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err(format!("linea {line_number}: nombre de feature vacio"));
    }
    let mut value = value_start.trim().to_string();
    while !value.contains(']') && *index + 1 < lines.len() {
        *index += 1;
        value.push(' ');
        value.push_str(strip_inline_comment(lines[*index]));
    }
    let values = parse_quoted_list(&value).map_err(|e| format!("linea {line_number}: {e}"))?;
    Ok((name, values))
}

/// Quita espacios de borde y un comentario `# ...` de una linea TOML simple.
fn strip_inline_comment(raw: &str) -> &str {
    raw.split('#').next().unwrap_or("").trim()
}

/// Extrae strings entre comillas de una lista `[..]`.
fn parse_quoted_list(value: &str) -> Result<Vec<String>, String> {
    let Some(start) = value.find('[') else {
        return Err(format!("valor de feature invalido: '{value}'"));
    };
    let Some(end) = value[start..].find(']').map(|offset| start + offset) else {
        return Err(format!("lista de feature sin ']': '{value}'"));
    };
    let inner = &value[start + 1..end];
    let parts: Vec<&str> = inner.split('"').collect();
    if parts.len().is_multiple_of(2) {
        return Err(format!("comillas desbalanceadas en '{value}'"));
    }
    Ok(parts
        .iter()
        .skip(1)
        .step_by(2)
        .map(|item| (*item).to_string())
        .collect())
}

/// Extrae la lista de strings de `pub const FEATURES: &[&str] = &[ ... ];`.
fn parse_features_const(source: &str) -> Result<Vec<String>, String> {
    let Some(const_pos) = source.find("const FEATURES") else {
        return Err("no se encontro `const FEATURES`".to_string());
    };
    let rest = &source[const_pos..];
    let Some(assign) = rest.find("= &[") else {
        return Err("FEATURES no usa la forma `= &[..]`".to_string());
    };
    let after = &rest[assign + 3..];
    let Some(end) = after.find("];") else {
        return Err("FEATURES sin cierre `];`".to_string());
    };
    parse_quoted_list(&after[..=end])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Escribe un workspace minimo con `Cargo.toml` y `features.rs`.
    fn write_fixture(root: &Path, manifest: &str, features_rs: &str) {
        let cargo = root.join("crates/ruscadb/Cargo.toml");
        fs::create_dir_all(cargo.parent().expect("padre")).expect("dirs");
        fs::write(cargo, manifest).expect("Cargo.toml");
        let features = root.join("crates/ruscadb/src/features.rs");
        fs::create_dir_all(features.parent().expect("padre")).expect("dirs");
        fs::write(features, features_rs).expect("features.rs");
    }

    /// AC-0262-04: pasa con el manifiesto coherente y falla en cada drift.
    #[test] // @spec AC-0262-04
    fn test_ac_0262_04_features_guard() {
        let base_manifest = "[features]\ndefault = [\"core\"]\ncore = []\nextra = [\"core\"]\n";
        let base_const = "pub const FEATURES: &[&str] = &[\n    \"core\",\n    \"extra\",\n];\n";
        let dir = tempfile::tempdir().expect("temporal");
        write_fixture(dir.path(), base_manifest, base_const);
        check_features(dir.path()).expect("manifiesto coherente");

        let cases: &[(&str, &str, &[&str])] = &[
            (
                base_manifest,
                "pub const FEATURES: &[&str] = &[\"core\"];\n",
                &["extra", "ausente"],
            ),
            (
                base_manifest,
                "pub const FEATURES: &[&str] = &[\"core\", \"extra\", \"ghost\"];\n",
                &["ghost", "sin declarar"],
            ),
            (
                base_manifest,
                "pub const FEATURES: &[&str] = &[\"core\", \"core\", \"extra\"];\n",
                &["core", "duplicada"],
            ),
            (
                "[features]\ndefault = [\"core\", \"missing\"]\ncore = []\nextra = [\"core\", \"ghost\"]\n",
                base_const,
                &["default", "missing", "ghost"],
            ),
        ];
        for (manifest, features_rs, needles) in cases {
            let case_dir = tempfile::tempdir().expect("temporal");
            write_fixture(case_dir.path(), manifest, features_rs);
            let error = check_features(case_dir.path()).expect_err("drift debe fallar");
            for needle in *needles {
                assert!(error.contains(needle), "falta '{needle}' en: {error}");
            }
        }
    }
}
