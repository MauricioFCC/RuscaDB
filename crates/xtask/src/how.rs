//! `how`: mapa de arquitectura legible para agentes (SPEC-0227).
//!
//! El comando explica el workspace sin inferir nada: las crates y las aristas
//! salen de `architecture.toml` (el mismo contrato que valida
//! `cargo xtask check-architecture`), las specs de su frontmatter, y los
//! gotchas de `size-baseline.txt` y `unsafe-allowlist.toml`.
//!
//! Estructura de salida (una seccion por crate): resumen, depende de,
//! consumido por, specs que la declaran, donde vive y gotchas.
//!
//! Complejidad O(F + L + E + S): una pasada por fichero y una por arista/spec.

use crate::graph::parse_architecture;
use crate::guards;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Maximo de ficheros listados en "Donde vive" por crate.
const FILES_SHOWN: usize = 8;

/// Maximo de specs listadas por crate (el resto se resume en un conteo).
const SPECS_SHOWN: usize = 12;

/// Error del comando `how`.
#[derive(Debug, PartialEq, Eq)]
pub enum HowError {
    /// La crate pedida no esta declarada en `architecture.toml`.
    UnknownCrate(String),
    /// No se pudo leer el workspace.
    Io(String),
}

impl fmt::Display for HowError {
    /// Mensaje accionable segun el tipo de error.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownCrate(name) => write!(
                formatter,
                "crate desconocida '{name}': no figura en architecture.toml"
            ),
            Self::Io(detail) => write!(formatter, "{detail}"),
        }
    }
}

impl From<std::io::Error> for HowError {
    /// Traduce errores de E/S a [`HowError::Io`].
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

impl std::error::Error for HowError {}

/// Metadatos de una spec relevantes para el mapa.
struct SpecMeta {
    /// Identificador (`SPEC-XXXX`).
    id: String,
    /// Nombre de la feature.
    feature: String,
    /// Estado declarado.
    status: String,
    /// Madurez declarada.
    maturity: String,
    /// Crates declaradas en `boundaries.crates`.
    crates: BTreeSet<String>,
}

/// Metricas de ficheros de una crate.
struct FileMetrics {
    /// Ficheros `.rs` de `src` como `(ruta relativa, lineas)`.
    files: Vec<(String, usize)>,
    /// Lineas totales de `src`.
    loc: usize,
    /// Atributos `#[test]` / `#[tokio::test]` en `src` y `tests`.
    unit_tests: usize,
    /// Ficheros `.rs` en `tests/`.
    integration_files: usize,
}

/// Renderiza el mapa completo o el detalle de una crate.
///
/// Args:
///     root: Raiz del workspace.
///     filter: Crate concreta, o `None` para el mapa completo.
///
/// Returns:
///     Markdown determinista listo para imprimir.
///
/// Errors:
///     [`HowError::UnknownCrate`] si `filter` no esta declarada;
///     [`HowError::Io`] si faltan o no se pueden leer los artefactos.
pub fn render(root: &Path, filter: Option<&str>) -> Result<String, HowError> {
    let graph = parse_architecture(&root.join("architecture.toml")).map_err(HowError::Io)?;
    let names = selected_crates(&graph, filter)?;
    let specs = scan_specs(root)?;
    let baseline =
        guards::read_size_baseline(&root.join("size-baseline.txt")).map_err(HowError::Io)?;
    let budget = guards::parse_budget(&root.join("unsafe-allowlist.toml")).map_err(HowError::Io)?;
    let threshold =
        guards::size_threshold(&root.join("architecture.toml")).unwrap_or(DEFAULT_THRESHOLD);
    let consumers = reverse_edges(&graph);
    let context = RenderContext {
        root,
        graph: &graph,
        consumers: &consumers,
        specs: &specs,
        baseline: &baseline,
        budget: &budget,
        threshold,
    };
    let mut output = String::new();
    push_header(&mut output, filter, graph.len());
    if filter.is_none() {
        push_graph_table(&mut output, &graph, &consumers);
    }
    for name in names {
        render_crate(&context, name, &mut output)?;
    }
    Ok(output)
}

/// Umbral por defecto si `architecture.toml` no lo declara.
const DEFAULT_THRESHOLD: usize = 800;

/// Cabecera comun del documento.
fn push_header(output: &mut String, filter: Option<&str>, crates: usize) {
    output.push_str("# Mapa de arquitectura de RuscaDB\n\n");
    output.push_str(
        "> Generado por `cargo xtask how`. Fuentes: `architecture.toml` (crates y\n\
         > aristas), `specs/*.md` (boundaries), `size-baseline.txt` y\n\
         > `unsafe-allowlist.toml`. No editar a mano: regenerar. Una arista\n\
         > `A -> B` significa que `A` declara depender de `B`.\n\n",
    );
    match filter {
        Some(name) => output.push_str(&format!("Detalle de la crate `{name}`.\n\n")),
        None => output.push_str(&format!("Crates declaradas: {crates}.\n\n")),
    }
}

/// Tabla global de aristas declaradas.
fn push_graph_table(
    output: &mut String,
    graph: &BTreeMap<String, BTreeSet<String>>,
    consumers: &BTreeMap<String, BTreeSet<String>>,
) {
    output.push_str("## Grafo declarado\n\n");
    output.push_str("| Crate | Depende de | Consumido por |\n");
    output.push_str("| --- | --- | --- |\n");
    for name in graph.keys() {
        let deps = cell(graph.get(name));
        let used_by = cell(consumers.get(name));
        output.push_str(&format!("| `{name}` | {deps} | {used_by} |\n"));
    }
    output.push('\n');
}

/// Celda markdown para un conjunto de crates (o `-` si esta vacio).
fn cell(values: Option<&BTreeSet<String>>) -> String {
    match values {
        Some(values) if !values.is_empty() => {
            let quoted: Vec<String> = values.iter().map(|value| format!("`{value}`")).collect();
            quoted.join(", ")
        }
        _ => "-".to_string(),
    }
}

/// Contexto compartido por el render de cada crate.
struct RenderContext<'a> {
    root: &'a Path,
    graph: &'a BTreeMap<String, BTreeSet<String>>,
    consumers: &'a BTreeMap<String, BTreeSet<String>>,
    specs: &'a [SpecMeta],
    baseline: &'a BTreeMap<String, usize>,
    budget: &'a BTreeMap<String, usize>,
    threshold: usize,
}

/// Devuelve las crates a listar y valida el filtro opcional.
fn selected_crates<'a>(
    graph: &'a BTreeMap<String, BTreeSet<String>>,
    filter: Option<&str>,
) -> Result<Vec<&'a String>, HowError> {
    match filter {
        Some(name) if !graph.contains_key(name) => Err(HowError::UnknownCrate(name.to_string())),
        Some(name) => Ok(graph
            .get_key_value(name)
            .map(|(key, _)| vec![key])
            .unwrap_or_default()),
        None => Ok(graph.keys().collect()),
    }
}

/// Renderiza la seccion de una crate dentro del mapa.
fn render_crate(
    context: &RenderContext<'_>,
    name: &str,
    output: &mut String,
) -> Result<(), HowError> {
    let description = crate_description(context.root, name);
    let files = measure_crate(context.root, name)?;
    let deps = context.graph.get(name).cloned().unwrap_or_default();
    let used_by = context.consumers.get(name).cloned().unwrap_or_default();
    let owned_specs: Vec<&SpecMeta> = context
        .specs
        .iter()
        .filter(|spec| spec.crates.contains(name))
        .collect();
    let frozen: Vec<(&String, usize)> = context
        .baseline
        .iter()
        .filter(|(route, _)| route.starts_with(&format!("crates/{name}/")))
        .map(|(route, lines)| (route, *lines))
        .collect();
    push_crate_section(
        output,
        name,
        &description,
        &deps,
        &used_by,
        &owned_specs,
        &files,
        &frozen,
        context.budget.get(name).copied().unwrap_or(0),
        context.threshold,
    );
    Ok(())
}

/// Seccion de una crate.
#[allow(clippy::too_many_arguments)]
fn push_crate_section(
    output: &mut String,
    name: &str,
    description: &str,
    deps: &BTreeSet<String>,
    used_by: &BTreeSet<String>,
    specs: &[&SpecMeta],
    files: &FileMetrics,
    frozen: &[(&String, usize)],
    unsafe_budget: usize,
    threshold: usize,
) {
    output.push_str(&format!("## Crate `{name}`\n\n"));
    push_crate_summary(output, description, deps, used_by, files);
    push_crate_specs(output, specs);
    push_crate_files(output, files);
    push_crate_gotchas(output, frozen, unsafe_budget, threshold);
}

/// Resume descripcion, dependencias, consumidores y metricas de ficheros.
fn push_crate_summary(
    output: &mut String,
    description: &str,
    deps: &BTreeSet<String>,
    used_by: &BTreeSet<String>,
    files: &FileMetrics,
) {
    output.push_str(&format!(
        "**Resumen.** {} × {} ficheros × {} lineas × {} tests × integracion: {} ficheros.\n\n",
        description,
        files.files.len(),
        files.loc,
        files.unit_tests,
        files.integration_files,
    ));
    output.push_str(&format!("**Depende de:** {}.\n\n", cell(Some(deps))));
    output.push_str(&format!("**Consumido por:** {}.\n\n", cell(Some(used_by))));
}

/// Lista las specs que declaran la crate (truncando si son muchas).
fn push_crate_specs(output: &mut String, specs: &[&SpecMeta]) {
    if specs.is_empty() {
        output.push_str("**Specs:** ninguna la declara en `boundaries.crates`.\n\n");
        return;
    }
    let mut rendered: Vec<String> = specs
        .iter()
        .map(|spec| {
            format!(
                "{} `{}` ({}, {})",
                spec.id, spec.feature, spec.status, spec.maturity
            )
        })
        .collect();
    if rendered.len() > SPECS_SHOWN {
        let remaining = rendered.len() - SPECS_SHOWN;
        rendered.truncate(SPECS_SHOWN);
        rendered.push(format!("... y {remaining} mas"));
    }
    output.push_str(&format!("**Specs:** {}.\n\n", rendered.join("; ")));
}

/// Lista los ficheros de la crate con su numero de lineas.
fn push_crate_files(output: &mut String, files: &FileMetrics) {
    output.push_str("**Donde vive:**\n\n");
    if files.files.is_empty() {
        output.push_str("- sin ficheros `.rs` en `src`\n\n");
        return;
    }
    for (route, lines) in files.files.iter().take(FILES_SHOWN) {
        output.push_str(&format!("- `{route}` ({lines} lineas)\n"));
    }
    if files.files.len() > FILES_SHOWN {
        output.push_str(&format!(
            "- ... y {} ficheros mas\n",
            files.files.len() - FILES_SHOWN
        ));
    }
    output.push('\n');
}

/// Lista los gotchas de tamano congelado y presupuesto `unsafe`.
fn push_crate_gotchas(
    output: &mut String,
    frozen: &[(&String, usize)],
    unsafe_budget: usize,
    threshold: usize,
) {
    output.push_str("**Gotchas:**\n\n");
    if frozen.is_empty() {
        output.push_str(&format!(
            "- Sin ficheros congelados sobre el umbral de {threshold} lineas.\n"
        ));
    } else {
        let (worst_route, worst_lines) = frozen
            .iter()
            .max_by_key(|(_, lines)| *lines)
            .map(|(route, lines)| ((*route).clone(), *lines))
            .unwrap_or_else(|| (String::new(), 0));
        output.push_str(&format!(
            "- Ficheros congelados sobre {threshold} lineas: {} (`size-baseline.txt`); mayor: `{worst_route}` ({worst_lines} lineas).\n",
            frozen.len()
        ));
    }
    output.push_str(&format!("- Presupuesto `unsafe` = {unsafe_budget}.\n\n"));
}

/// Descripcion declarada en `crates/<name>/Cargo.toml`.
fn crate_description(root: &Path, name: &str) -> String {
    let path = root.join("crates").join(name).join("Cargo.toml");
    let Ok(text) = fs::read_to_string(path) else {
        return "sin descripcion".to_string();
    };
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("description") else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let value = rest.trim().trim_matches('"');
        if !value.is_empty() && value != "true" {
            return value.to_string();
        }
    }
    "sin descripcion".to_string()
}

/// Construye el mapa inverso de aristas declaradas.
fn reverse_edges(graph: &BTreeMap<String, BTreeSet<String>>) -> BTreeMap<String, BTreeSet<String>> {
    let mut consumers: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for name in graph.keys() {
        consumers.entry(name.clone()).or_default();
    }
    for (name, deps) in graph {
        for dependency in deps {
            consumers
                .entry(dependency.clone())
                .or_default()
                .insert(name.clone());
        }
    }
    consumers
}

/// Lee las specs y extrae id, feature, estado, madurez y crates de frontera.
fn scan_specs(root: &Path) -> Result<Vec<SpecMeta>, HowError> {
    let mut paths: Vec<PathBuf> = fs::read_dir(root.join("specs"))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
        .collect();
    paths.sort();
    let mut specs = Vec::new();
    for path in paths {
        let file = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if file.starts_with('_') {
            continue;
        }
        let text = fs::read_to_string(&path)?;
        let Some(header) = guards::frontmatter(&text) else {
            continue;
        };
        specs.push(SpecMeta {
            id: guards::field(&header, "id"),
            feature: guards::field(&header, "feature"),
            status: guards::field(&header, "status"),
            maturity: guards::field(&header, "maturity"),
            crates: boundary_crates(&header),
        });
    }
    specs.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(specs)
}

/// Extrae las crates de `boundaries.crates: [a, b]` del frontmatter.
fn boundary_crates(header: &str) -> BTreeSet<String> {
    let mut crates = BTreeSet::new();
    for line in header.lines() {
        let Some(rest) = line.trim().strip_prefix("crates:") else {
            continue;
        };
        let rest = rest.trim();
        let Some(inner) = rest
            .strip_prefix('[')
            .and_then(|value| value.strip_suffix(']'))
        else {
            continue;
        };
        for item in inner.split(',') {
            let name = item.trim().trim_matches('"').trim_matches('\'');
            if !name.is_empty() {
                crates.insert(name.to_string());
            }
        }
        break;
    }
    crates
}

/// Mide ficheros, lineas y tests de una crate en una sola pasada.
fn measure_crate(root: &Path, name: &str) -> Result<FileMetrics, HowError> {
    let mut paths = Vec::new();
    collect_rs(&root.join("crates").join(name).join("src"), &mut paths)?;
    let mut files = Vec::new();
    let mut loc = 0;
    let mut unit_tests = 0;
    for path in paths {
        let text = fs::read_to_string(&path)?;
        let lines = text.lines().count();
        loc += lines;
        unit_tests += test_attributes(&text);
        files.push((relative(root, &path), lines));
    }
    let mut test_paths = Vec::new();
    collect_rs(
        &root.join("crates").join(name).join("tests"),
        &mut test_paths,
    )?;
    let integration_files = test_paths.len();
    for path in test_paths {
        let text = fs::read_to_string(&path)?;
        unit_tests += test_attributes(&text);
    }
    files.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    Ok(FileMetrics {
        files,
        loc,
        unit_tests,
        integration_files,
    })
}

/// Cuenta atributos de test en un fuente.
fn test_attributes(text: &str) -> usize {
    text.matches("#[test]").count() + text.matches("#[tokio::test]").count()
}

/// Recolecta `.rs` bajo `dir` (vacio si no existe).
fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), HowError> {
    if !dir.exists() {
        return Ok(());
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_rs(&path, out)?;
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// Ruta relativa a la raiz con separadores `/`.
fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Punto de entrada del subcomando `how`.
///
/// Args:
///     filter: Crate concreta, o `None` para todo el workspace.
///
/// Returns:
///     Exito si imprime el mapa; 2 si la crate no esta declarada; 1 si falla E/S.
pub fn run(filter: Option<String>) -> ExitCode {
    let Some(root) = crate::workspace_root() else {
        eprintln!("[FAIL] xtask how: no se pudo determinar la raiz del workspace");
        return ExitCode::from(2);
    };
    match render(&root, filter.as_deref()) {
        Ok(markdown) => {
            print!("{markdown}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            let code = if matches!(error, HowError::UnknownCrate(_)) {
                2
            } else {
                1
            };
            eprintln!("[FAIL] xtask how: {error}");
            ExitCode::from(code)
        }
    }
}

#[cfg(test)]
mod tests {
    //! Tests de aceptacion de SPEC-0227 (`cargo xtask how`).

    use super::{HowError, render};
    use std::fs;
    use std::path::Path;
    use tempfile::{TempDir, tempdir};

    /// Workspace minimo con dos crates (`b` depende de `a`), una spec y gotchas.
    struct Fixture {
        /// Directorio temporal; se borra al soltar el fixture.
        dir: TempDir,
    }

    impl Fixture {
        /// Crea el fixture completo en un directorio temporal.
        fn new() -> Result<Self, std::io::Error> {
            let dir = tempdir()?;
            let root = dir.path();
            fs::create_dir_all(root.join("crates/a/src"))?;
            fs::create_dir_all(root.join("crates/b/src"))?;
            fs::create_dir_all(root.join("crates/b/tests"))?;
            fs::create_dir_all(root.join("specs"))?;
            fs::write(
                root.join("architecture.toml"),
                "[crates]\n\"a\" = []\n\"b\" = [\"a\"]\n",
            )?;
            fs::write(
                root.join("crates/a/Cargo.toml"),
                "[package]\nname = \"a\"\ndescription = \"crate base\"\n",
            )?;
            fs::write(
                root.join("crates/b/Cargo.toml"),
                "[package]\nname = \"b\"\ndescription = \"crate derivada\"\n",
            )?;
            fs::write(
                root.join("crates/a/src/lib.rs"),
                "pub fn a() {}\n\n#[test]\nfn demo() {}\n",
            )?;
            fs::write(root.join("crates/b/src/lib.rs"), "pub fn b() {}\n")?;
            fs::write(
                root.join("crates/b/tests/integration.rs"),
                "#[test]\nfn it_works() {}\n",
            )?;
            fs::write(
                root.join("specs/demo.md"),
                "---\nid: SPEC-9001\nfeature: demo\nstatus: implemented\nmaturity: real\nboundaries:\n  crates: [a]\n---\n\n# Demo\n",
            )?;
            fs::write(root.join("size-baseline.txt"), "crates/a/src/lib.rs|1234\n")?;
            fs::write(
                root.join("unsafe-allowlist.toml"),
                "[budget]\na = 7\nb = 0\n",
            )?;
            Ok(Self { dir })
        }

        /// Raiz del workspace fixture.
        fn root(&self) -> &Path {
            self.dir.path()
        }
    }

    /// AC-0227-01: sin filtro se emite una seccion por crate declarada.
    #[test]
    // @spec AC-0227-01
    fn test_ac_0227_01_how_lists_declared_graph() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new()?;
        let map = render(fixture.root(), None)?;
        let first = map.find("## Crate `a`").unwrap_or(usize::MAX);
        let second = map.find("## Crate `b`").unwrap_or(usize::MAX);
        assert!(first < second, "orden no determinista:\n{map}");
        assert!(
            map.contains("Crates declaradas: 2"),
            "falta el total:\n{map}"
        );
        assert!(
            map.contains("**Depende de:** `a`."),
            "la crate b no declara su arista:\n{map}"
        );
        assert!(
            map.contains("**Consumido por:** `b`."),
            "la crate a no lista consumidores:\n{map}"
        );
        Ok(())
    }

    /// AC-0227-02: el filtro detalla descripcion, specs y gotchas de una crate.
    #[test]
    // @spec AC-0227-02
    fn test_ac_0227_02_how_details_single_crate() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new()?;
        let map = render(fixture.root(), Some("a"))?;
        assert!(map.contains("crate base"), "falta la descripcion:\n{map}");
        assert!(map.contains("SPEC-9001 `demo`"), "falta la spec:\n{map}");
        assert!(
            map.contains("Ficheros congelados sobre 800 lineas: 1"),
            "falta el gotcha de tamano:\n{map}"
        );
        assert!(
            map.contains("`crates/a/src/lib.rs` (1234 lineas)"),
            "falta el peor fichero:\n{map}"
        );
        assert!(
            map.contains("Presupuesto `unsafe` = 7."),
            "falta el presupuesto unsafe:\n{map}"
        );
        assert!(!map.contains("## Crate `b`"), "el filtro no acoto:\n{map}");
        Ok(())
    }

    /// AC-0227-03: una crate no declarada produce `UnknownCrate` con el nombre.
    #[test]
    // @spec AC-0227-03
    fn test_ac_0227_03_how_unknown_crate() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new()?;
        match render(fixture.root(), Some("no-existe")) {
            Err(HowError::UnknownCrate(name)) => assert_eq!(name, "no-existe"),
            other => panic!("esperaba UnknownCrate, obtuve {other:?}"),
        }
        Ok(())
    }

    /// AC-0227-04: crates y aristas impresas coinciden con el contrato declarado.
    #[test]
    // @spec AC-0227-04
    fn test_ac_0227_04_how_matches_declared_graph() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new()?;
        let map = render(fixture.root(), None)?;
        assert_eq!(
            map.matches("## Crate `").count(),
            2,
            "crates inventadas:\n{map}"
        );
        assert!(
            map.contains("| `b` | `a` | - |"),
            "arista b -> a ausente o distinta:\n{map}"
        );
        assert!(
            map.contains("| `a` | - | `b` |"),
            "arista inversa a <- b ausente o distinta:\n{map}"
        );
        Ok(())
    }
}
