//! Ratchet de complejidad por funcion (SPEC-0262, FF-06 del roadmap).
//!
//! Mide lineas y complejidad ciclomatica simple por funcion de produccion y
//! congela las que superan los umbrales de `[complexity]` en
//! `architecture.toml`. El baseline solo baja: un crecimiento o una funcion
//! nueva sobre umbral falla incluso con `--update`.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

use crate::source::SourceFile;

/// Baseline versionado del ratchet de complejidad (`ruta::nombre#ordinal|L|C`).
const COMPLEXITY_BASELINE: &str = "complexity-baseline.txt";
/// Cabecera del baseline (documenta como regenerarlo).
const COMPLEXITY_HEADER: &str = "# Ratchet de complejidad (SPEC-0262): solo baja; regenera con `cargo xtask check-complexity --update`.\n\
     # Formato: ruta::nombre#ordinal|lineas|complejidad_ciclomatica_simple.\n";
/// Umbral por defecto de lineas por funcion (FF-06).
const DEFAULT_MAX_LINES: usize = 60;
/// Umbral por defecto de complejidad ciclomatica simple (FF-06).
const DEFAULT_MAX_CYCLOMATIC: usize = 10;

/// Umbrales del ratchet de complejidad leidos de `architecture.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ComplexityThresholds {
    /// Lineas maximas por funcion.
    pub(crate) max_lines: usize,
    /// Complejidad ciclomatica simple maxima.
    pub(crate) max_cyclomatic: usize,
}

/// Metrica de una funcion individual.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FunctionMetric {
    /// Clave estable `ruta::nombre#ordinal`.
    pub(crate) key: String,
    /// Nombre de la funcion.
    pub(crate) name: String,
    /// Linea inicial (1-based) en el fuente.
    pub(crate) line: usize,
    /// Lineas inclusivas desde `fn` hasta la llave de cierre.
    pub(crate) lines: usize,
    /// Complejidad ciclomatica simple segun la formula documentada.
    pub(crate) cyclomatic: usize,
}

/// Presupuesto congelado de una funcion en el baseline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Budget {
    lines: usize,
    cyclomatic: usize,
}

/// Ejecuta `check-complexity [--update]`.
///
/// Args:
///     root: Raiz del workspace.
///     update: Si es `true`, reescribe el baseline solo si no hay regresiones.
///
/// Returns:
///     `Ok(())` si todas las funciones sobre umbral caben en su presupuesto.
///
/// Errors:
///     Texto accionable con `ruta:linea`, metricas y presupuesto.
pub(crate) fn check_complexity(root: &Path, update: bool) -> Result<(), String> {
    let thresholds = read_thresholds(&root.join("architecture.toml"))?;
    let measured = measure_over_threshold(root, &thresholds)?;
    let baseline_path = root.join(COMPLEXITY_BASELINE);
    let previous = read_baseline(&baseline_path)?;

    if update && !baseline_path.exists() {
        write_baseline(&baseline_path, &measured)?;
        println!(
            "[OK] check_complexity: baseline inicial con {} funciones sobre umbral ({} lineas / {} complejidad).",
            measured.len(),
            thresholds.max_lines,
            thresholds.max_cyclomatic
        );
        return Ok(());
    }

    let errors = collect_regressions(&measured, &previous, &thresholds);
    if !errors.is_empty() {
        return Err(errors.join("\n  - "));
    }
    if update {
        write_baseline(&baseline_path, &measured)?;
        println!(
            "[OK] check_complexity: baseline rebajado ({} funciones sobre umbral).",
            measured.len()
        );
        return Ok(());
    }
    println!(
        "[OK] check_complexity: {} funciones sobre umbral dentro de presupuesto (umbral {} lineas / {} complejidad).",
        measured.len(),
        thresholds.max_lines,
        thresholds.max_cyclomatic
    );
    Ok(())
}

/// Compara lo medido contra el baseline y devuelve los errores accionables.
fn collect_regressions(
    measured: &BTreeMap<String, FunctionMetric>,
    previous: &BTreeMap<String, Budget>,
    thresholds: &ComplexityThresholds,
) -> Vec<String> {
    let mut errors = Vec::new();
    for (key, metric) in measured {
        match previous.get(key) {
            None => errors.push(format!(
                "funcion nueva sobre umbral: {key} en linea {} ({} lineas, complejidad {}; umbral {} / {}); extrae un helper o justifica el diseno",
                metric.line,
                metric.lines,
                metric.cyclomatic,
                thresholds.max_lines,
                thresholds.max_cyclomatic
            )),
            Some(budget)
                if metric.lines > budget.lines || metric.cyclomatic > budget.cyclomatic =>
            {
                errors.push(format!(
                    "{key}: linea {}, {} lineas / complejidad {} > presupuesto {} / {} (extrae helper, no crezcas)",
                    metric.line, metric.lines, metric.cyclomatic, budget.lines, budget.cyclomatic
                ));
            }
            Some(_) => {}
        }
    }
    errors
}

/// Lee `[complexity]` de `architecture.toml` (defaults FF-06 si falta).
///
/// Args:
///     path: Ruta de `architecture.toml`.
///
/// Returns:
///     Umbrales de lineas y complejidad.
///
/// Errors:
///     Texto accionable si el fichero o un umbral no se pueden leer.
pub(crate) fn read_thresholds(path: &Path) -> Result<ComplexityThresholds, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut thresholds = ComplexityThresholds {
        max_lines: DEFAULT_MAX_LINES,
        max_cyclomatic: DEFAULT_MAX_CYCLOMATIC,
    };
    let mut in_complexity = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_complexity = trimmed == "[complexity]";
            continue;
        }
        if !in_complexity || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((name, value)) = trimmed.split_once('=') else {
            continue;
        };
        let value = value.trim();
        let parsed = value.parse::<usize>().map_err(|_| {
            format!(
                "{}: umbral invalido '{}' para '{}'",
                path.display(),
                value,
                name.trim()
            )
        })?;
        match name.trim() {
            "max_lines" => thresholds.max_lines = parsed,
            "max_cyclomatic" => thresholds.max_cyclomatic = parsed,
            _ => {}
        }
    }
    Ok(thresholds)
}

/// Mide las funciones que superan algun umbral en `crates/*/src`.
///
/// Args:
///     root: Raiz del workspace.
///     thresholds: Umbrales a aplicar.
///
/// Returns:
///     Mapa ordenado `clave -> metrica`.
///
/// Errors:
///     Texto accionable si una fuente no se puede leer.
fn measure_over_threshold(
    root: &Path,
    thresholds: &ComplexityThresholds,
) -> Result<BTreeMap<String, FunctionMetric>, String> {
    let sources = crate::source::collect_sources(root)?;
    let mut measured = BTreeMap::new();
    for source in &sources {
        for metric in scan_functions(source) {
            if metric.lines > thresholds.max_lines || metric.cyclomatic > thresholds.max_cyclomatic
            {
                measured.insert(metric.key.clone(), metric);
            }
        }
    }
    Ok(measured)
}

/// Escanea las funciones de un fuente saneado y calcula lineas y complejidad.
///
/// Formula de complejidad simple:
/// `C = 1 + (if + while + for + loop + match) + && + || + ?`.
///
/// Args:
///     source: Fuente con comentarios/strings saneados y tests enmascarados.
///
/// Returns:
///     Metricas de todas las funciones detectadas, en orden de aparicion.
pub(crate) fn scan_functions(source: &SourceFile) -> Vec<FunctionMetric> {
    let chars: Vec<char> = source.production.chars().collect();
    let starts = line_starts(&chars);
    let mut ordinals: HashMap<String, usize> = HashMap::new();
    let mut metrics = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !(chars[i].is_alphabetic() || chars[i] == '_') {
            i += 1;
            continue;
        }
        let start = i;
        i = ident_end(&chars, i);
        if chars[start..i].iter().collect::<String>() != "fn" {
            continue;
        }
        let Some(parsed) = parse_function(&chars, start, i, &starts) else {
            continue;
        };
        let ordinal = ordinals.entry(parsed.name.clone()).or_insert(0);
        *ordinal += 1;
        metrics.push(FunctionMetric {
            key: format!("{}::{}#{}", source.relative, parsed.name, *ordinal),
            name: parsed.name,
            line: parsed.line,
            lines: parsed.lines,
            cyclomatic: parsed.cyclomatic,
        });
        i = parsed.end + 1;
    }
    metrics
}

/// Resultado del parseo textual de una funcion.
struct ParsedFunction {
    name: String,
    line: usize,
    lines: usize,
    cyclomatic: usize,
    end: usize,
}

/// Posiciones donde empieza cada linea del fuente (indice 0 = linea 1).
fn line_starts(chars: &[char]) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (index, ch) in chars.iter().enumerate() {
        if *ch == '\n' {
            starts.push(index + 1);
        }
    }
    starts
}

/// Linea 1-based en la posicion `position`.
fn line_of(starts: &[usize], position: usize) -> usize {
    starts.partition_point(|start| *start <= position)
}

/// Indice siguiente al identificador que empieza en `start`.
fn ident_end(chars: &[char], start: usize) -> usize {
    let mut end = start;
    while end < chars.len() && (chars[end].is_alphanumeric() || chars[end] == '_') {
        end += 1;
    }
    end
}

/// Parsea `fn nombre...(...) { ... }` desde el token `fn` en `token_start`.
fn parse_function(
    chars: &[char],
    token_start: usize,
    after_fn: usize,
    starts: &[usize],
) -> Option<ParsedFunction> {
    let name_start = skip_whitespace(chars, after_fn);
    if !(chars
        .get(name_start)
        .is_some_and(|ch| ch.is_alphabetic() || *ch == '_'))
    {
        return None;
    }
    let name_end = ident_end(chars, name_start);
    let name: String = chars[name_start..name_end].iter().collect();
    let open = find_param_open(chars, name_end)?;
    let close = match_paren(chars, open)?;
    let body_start = find_body_open(chars, close + 1)?;
    let body_end = match_brace(chars, body_start)?;
    let start_line = line_of(starts, token_start);
    let end_line = line_of(starts, body_end);
    Some(ParsedFunction {
        name,
        line: start_line,
        lines: end_line.saturating_sub(start_line) + 1,
        cyclomatic: cyclomatic_complexity(&chars[body_start..=body_end]),
        end: body_end,
    })
}

/// Primer indice no blanco desde `from`.
fn skip_whitespace(chars: &[char], from: usize) -> usize {
    let mut index = from;
    while index < chars.len() && chars[index].is_whitespace() {
        index += 1;
    }
    index
}

/// Busca el `(` de la lista de parametros a profundidad de genericos 0.
fn find_param_open(chars: &[char], from: usize) -> Option<usize> {
    let mut angle = 0i32;
    let mut cursor = from;
    while cursor < chars.len() {
        match chars[cursor] {
            '<' => angle += 1,
            '>' if cursor == 0 || chars[cursor - 1] != '-' => {
                if angle > 0 {
                    angle -= 1;
                }
            }
            '(' if angle == 0 => return Some(cursor),
            ';' | '{' => return None,
            _ => {}
        }
        cursor += 1;
    }
    None
}

/// Empareja parentesis desde `open` y devuelve el indice de cierre.
fn match_paren(chars: &[char], open: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut cursor = open;
    while cursor < chars.len() {
        match chars[cursor] {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(cursor);
                }
            }
            _ => {}
        }
        cursor += 1;
    }
    None
}

/// Busca la `{` del cuerpo de la funcion (o retorna `None` si termina en `;`).
fn find_body_open(chars: &[char], from: usize) -> Option<usize> {
    let mut cursor = from;
    while cursor < chars.len() {
        match chars[cursor] {
            '{' => return Some(cursor),
            ';' => return None,
            _ => {}
        }
        cursor += 1;
    }
    None
}

/// Empareja llaves desde `open` y devuelve el indice de cierre.
fn match_brace(chars: &[char], open: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut cursor = open;
    while cursor < chars.len() {
        match chars[cursor] {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(cursor);
                }
            }
            _ => {}
        }
        cursor += 1;
    }
    None
}

/// Calcula `1 + decisiones + operadores logicos + ?` sobre el cuerpo saneado.
fn cyclomatic_complexity(chars: &[char]) -> usize {
    let mut complexity = 1usize;
    let mut i = 0;
    while i < chars.len() {
        if let Some(next) = count_operator(chars, i) {
            complexity += 1;
            i = next;
            continue;
        }
        if let Some(next) = count_decision_keyword(chars, i) {
            complexity += 1;
            i = next;
            continue;
        }
        i += 1;
    }
    complexity
}

/// Consume `&&`, `||` o `?` en `i` y devuelve el indice siguiente.
///
/// Un `||` precedido por contexto de inicio de expresion es una closure
/// vacia (`move ||`, `foo(|| ...)`, `=> ||`), no un OR logico; no suma.
fn count_operator(chars: &[char], i: usize) -> Option<usize> {
    match chars[i] {
        '&' if chars.get(i + 1) == Some(&'&') => Some(i + 2),
        '|' if chars.get(i + 1) == Some(&'|') => (!looks_like_closure(chars, i)).then_some(i + 2),
        '?' => Some(i + 1),
        _ => None,
    }
}

/// Indice del primer caracter no blanco anterior a `position`.
fn previous_non_space(chars: &[char], position: usize) -> Option<usize> {
    let mut index = position;
    while index > 0 {
        index -= 1;
        if !chars[index].is_whitespace() {
            return Some(index);
        }
    }
    None
}

/// Heuristica determinista para distinguir `||` de closure vacia de OR logico.
fn looks_like_closure(chars: &[char], position: usize) -> bool {
    let Some(previous) = previous_non_space(chars, position) else {
        return true;
    };
    match chars[previous] {
        '(' | ',' | '{' | '[' | ';' | ':' => true,
        '=' => {
            let before = previous_non_space(chars, previous).map(|index| chars[index]);
            !matches!(before, Some('=' | '!' | '<' | '>'))
        }
        '>' => previous_non_space(chars, previous).map(|index| chars[index]) == Some('='),
        ch if ch.is_alphanumeric() || ch == '_' => {
            let mut start = previous;
            while start > 0 && (chars[start - 1].is_alphanumeric() || chars[start - 1] == '_') {
                start -= 1;
            }
            let word: String = chars[start..=previous].iter().collect();
            matches!(word.as_str(), "move" | "async" | "return" | "yield")
        }
        _ => false,
    }
}

/// Consume un identificador en `i` si es una decision y devuelve su final.
fn count_decision_keyword(chars: &[char], i: usize) -> Option<usize> {
    if !(chars[i].is_alphabetic() || chars[i] == '_') {
        return None;
    }
    let end = ident_end(chars, i);
    let token: String = chars[i..end].iter().collect();
    matches!(token.as_str(), "if" | "while" | "for" | "loop" | "match").then_some(end)
}

/// Lee `complexity-baseline.txt` (`clave|lineas|complejidad`).
fn read_baseline(path: &Path) -> Result<BTreeMap<String, Budget>, String> {
    let mut budgets = BTreeMap::new();
    if !path.exists() {
        return Ok(budgets);
    }
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.rsplitn(3, '|');
        let (Some(cyclomatic), Some(lines), Some(key)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(format!(
                "{}:{}: linea invalida (formato clave|lineas|complejidad)",
                path.display(),
                index + 1
            ));
        };
        let lines = lines.trim().parse::<usize>().map_err(|_| {
            format!(
                "{}:{}: lineas invalidas '{}'",
                path.display(),
                index + 1,
                lines.trim()
            )
        })?;
        let cyclomatic = cyclomatic.trim().parse::<usize>().map_err(|_| {
            format!(
                "{}:{}: complejidad invalida '{}'",
                path.display(),
                index + 1,
                cyclomatic.trim()
            )
        })?;
        budgets.insert(key.trim().to_string(), Budget { lines, cyclomatic });
    }
    Ok(budgets)
}

/// Reescribe el baseline de forma determinista (claves ordenadas).
fn write_baseline(path: &Path, measured: &BTreeMap<String, FunctionMetric>) -> Result<(), String> {
    let mut text = String::from(COMPLEXITY_HEADER);
    for (key, metric) in measured {
        text.push_str(&format!("{key}|{}|{}\n", metric.lines, metric.cyclomatic));
    }
    fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Escribe un fichero creando sus directorios.
    fn write_file(root: &Path, relative: &str, body: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().expect("padre")).expect("crear directorios");
        fs::write(path, body).expect("escribir fichero");
    }

    /// Escribe umbrales de complejidad en `architecture.toml`.
    fn write_thresholds(root: &Path, max_lines: usize, max_cyclomatic: usize) {
        write_file(
            root,
            "architecture.toml",
            &format!("[complexity]\nmax_lines = {max_lines}\nmax_cyclomatic = {max_cyclomatic}\n"),
        );
    }

    /// Recoge las metricas de un fixture temporal.
    fn metrics_of(root: &Path) -> Vec<FunctionMetric> {
        let sources = crate::source::collect_sources(root).expect("fuentes");
        sources
            .iter()
            .flat_map(scan_functions)
            .collect::<Vec<FunctionMetric>>()
    }

    /// AC-0262-01: mide lineas y complejidad simple ignorando tests, strings,
    /// raw strings, comentarios y literales de caracter.
    #[test] // @spec AC-0262-01
    fn test_ac_0262_01_complexity_scanner() {
        let dir = tempfile::tempdir().expect("temporal");
        write_file(
            dir.path(),
            "crates/demo/src/lib.rs",
            r##"fn simple() {
    let text = "if while for match && || ?";
    let raw = r#"fn fake() { if true {} }"#;
    // if true { }
    let quote = '{';
    if text.len() > 2 && raw.len() > 1 {
        let value = Some(1)?;
        match value { _ => 1 }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    fn test_helper() {
        if true { let _ = foo().expect("x"); }
        let s = "panic!";
        let c = '{';
    }
}

#[cfg(all(test, feature = "alp"))]
mod feature_tests {
    fn heavy() { while true { for _ in 0..2 { } } }
}
"##,
        );
        let metrics = metrics_of(dir.path());
        assert_eq!(
            metrics.len(),
            1,
            "solo la funcion de produccion: {metrics:?}"
        );
        let metric = &metrics[0];
        assert_eq!(metric.name, "simple");
        assert_eq!(metric.key, "crates/demo/src/lib.rs::simple#1");
        assert_eq!(metric.line, 1);
        assert_eq!(metric.lines, 10);
        assert_eq!(metric.cyclomatic, 1 + 3 + 1, "if + && + ? + match");
    }

    /// AC-0262-02: el ratchet bloquea crecimiento y funciones nuevas; --update
    /// solo baja y poda.
    #[test] // @spec AC-0262-02
    fn test_ac_0262_02_complexity_ratchet() {
        let dir = tempfile::tempdir().expect("temporal");
        let root = dir.path();
        write_thresholds(root, 5, 2);
        write_file(
            root,
            "crates/demo/src/lib.rs",
            "fn big() {\n    let a = 1;\n    let b = 2;\n    if a > 0 && b > 0 {\n        let _ = a + b;\n    }\n}\n",
        );
        check_complexity(root, false).expect_err("sin baseline debe fallar como nueva");
        check_complexity(root, true).expect("baseline inicial");
        let baseline = fs::read_to_string(root.join(COMPLEXITY_BASELINE)).expect("baseline");
        assert!(
            baseline.contains("crates/demo/src/lib.rs::big#1|7|3"),
            "{baseline}"
        );
        check_complexity(root, false).expect("dentro de presupuesto");

        write_file(
            root,
            "crates/demo/src/lib.rs",
            "fn big() {\n    let a = 1;\n    let b = 2;\n    if a > 0 && b > 0 {\n        while a < b {\n            let _ = a;\n        }\n    }\n}\n",
        );
        let error = check_complexity(root, false).expect_err("crecimiento falla");
        assert!(error.contains("presupuesto"), "{error}");
        assert!(error.contains("big#1"), "{error}");
        check_complexity(root, true).expect_err("update no sube");

        write_file(
            root,
            "crates/demo/src/lib.rs",
            "fn big() {\n    let a = 1;\n    if a > 0 { }\n}\n",
        );
        check_complexity(root, true).expect("update poda funcion resuelta");
        let baseline = fs::read_to_string(root.join(COMPLEXITY_BASELINE)).expect("baseline");
        assert!(!baseline.contains("big#1"), "{baseline}");

        write_file(
            root,
            "crates/demo/src/lib.rs",
            "fn big() {\n    let a = 1;\n}\nfn nueva() {\n    if a { }\n    while b { }\n    for _ in 0..2 { }\n}\n",
        );
        let error = check_complexity(root, true).expect_err("nueva no se auto-inscribe");
        assert!(error.contains("funcion nueva"), "{error}");
        assert!(error.contains("nueva#1"), "{error}");
        let baseline = fs::read_to_string(root.join(COMPLEXITY_BASELINE)).expect("baseline");
        assert!(!baseline.contains("nueva#1"), "{baseline}");
    }

    /// AC-0263-01: `||` de closure vacia no cuenta como OR logico; el OR
    /// logico (`a || b`) si cuenta.
    #[test] // @spec AC-0263-01
    fn test_ac_0263_01_complexity_ignores_closure_or() {
        let dir = tempfile::tempdir().expect("temporal");
        write_file(
            dir.path(),
            "crates/demo/src/lib.rs",
            r#"fn logic() {
    let a = flag || other;
    let b = name == "x" || fallback;
    let c = items.iter().any(|| true);
    let d = items.iter().find(move || false);
    let e = match a {
        true => || 1,
        false => || 2,
    };
}
"#,
        );
        let metrics = metrics_of(dir.path());
        assert_eq!(metrics.len(), 1, "{metrics:?}");
        assert_eq!(metrics[0].name, "logic");
        assert_eq!(metrics[0].cyclomatic, 1 + 2 + 1, "dos OR logicos + match");
    }

    /// El parser de umbrales usa default FF-06 si la seccion no existe.
    #[test]
    fn thresholds_default_to_ff06() {
        let dir = tempfile::tempdir().expect("temporal");
        let path: PathBuf = dir.path().join("architecture.toml");
        fs::write(&path, "[size]\nthreshold = 800\n").expect("escribir");
        let thresholds = read_thresholds(&path).expect("umbrales");
        assert_eq!(thresholds.max_lines, DEFAULT_MAX_LINES);
        assert_eq!(thresholds.max_cyclomatic, DEFAULT_MAX_CYCLOMATIC);
    }
}
