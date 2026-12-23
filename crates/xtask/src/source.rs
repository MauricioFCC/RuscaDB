//! Escaneo textual de fuentes Rust para los guards de `xtask` (SPEC-0262).
//!
//! El saneado reemplaza comentarios y literales por espacios conservando los
//! saltos de linea, de modo que las lineas reportadas coinciden con el fuente
//! original. No es un parser completo: es el minimo deterministico para que
//! los ratchets no cuenten llaves o marcadores dentro de strings, comentarios
//! ni modulos `#[cfg(test)]`.

use std::fs;
use std::path::Path;

/// Fichero Rust de produccion ya saneado.
pub(crate) struct SourceFile {
    /// Ruta relativa a la raiz del workspace (separador `/`).
    pub(crate) relative: String,
    /// Fuente saneado con los items `#[cfg(test)]` enmascarados; conserva el
    /// numero de lineas del fuente original.
    pub(crate) production: String,
}

/// Recorre `crates/*/src/**/*.rs` y devuelve cada fichero de produccion
/// saneado (excluye `*_tests.rs` y `crash_tests.rs`).
///
/// Args:
///     root: Raiz del workspace.
///
/// Returns:
///     Ficheros ordenados por ruta relativa.
///
/// Errors:
///     Texto accionable si un directorio o fichero no se puede leer.
pub(crate) fn collect_sources(root: &Path) -> Result<Vec<SourceFile>, String> {
    let crates_dir = root.join("crates");
    let mut entries: Vec<_> = fs::read_dir(&crates_dir)
        .map_err(|e| format!("{}: {e}", crates_dir.display()))?
        .filter_map(Result::ok)
        .collect();
    entries.sort_by_key(|entry| entry.file_name());
    let mut files = Vec::new();
    for entry in entries {
        let src = entry.path().join("src");
        if src.is_dir() {
            crate::guards::collect_rs(&src, &mut files)?;
        }
    }
    files.sort();
    let mut sources = Vec::new();
    for file in files {
        let relative = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        if is_test_file(&relative) {
            continue;
        }
        let raw = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let sanitized = strip_comments_and_strings(&raw);
        let production = mask_test_items(&sanitized);
        sources.push(SourceFile {
            relative,
            production,
        });
    }
    Ok(sources)
}

/// `true` si el fichero es una suite de tests excluida del codigo de produccion.
fn is_test_file(relative: &str) -> bool {
    relative.ends_with("crash_tests.rs")
        || relative.ends_with("_tests.rs")
        || relative.ends_with("/tests.rs")
}

/// Sanea un fuente Rust: reemplaza comentarios (de linea y anidados) y
/// literales (strings, raw strings y chars) por espacios, preservando `\n`.
///
/// Args:
///     source: Texto Rust original.
///
/// Returns:
///     Texto con el mismo numero de lineas y sin ruido en llaves/tokens.
pub(crate) fn strip_comments_and_strings(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < chars.len() {
        if let Some(next) = consume_non_code(&chars, i, &mut out) {
            i = next;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Consume el comentario o literal que empiece en `i`, si lo hay.
fn consume_non_code(chars: &[char], i: usize, out: &mut String) -> Option<usize> {
    if let Some(next) = consume_raw_string(chars, i, out) {
        return Some(next);
    }
    if chars[i] == '/' && chars.get(i + 1) == Some(&'/') {
        return Some(consume_line_comment(chars, i, out));
    }
    if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
        return Some(consume_block_comment(chars, i, out));
    }
    if chars[i] == '"' {
        return Some(consume_string(chars, i, out));
    }
    if chars[i] == '\''
        && let Some(end) = char_literal_end(chars, i)
    {
        for &ch in &chars[i..end] {
            out.push(blank(ch));
        }
        return Some(end);
    }
    None
}

/// Consume un raw string (`r"..."`, `r#"..."#`, `br##"..."##`) si empieza en
/// `start` y devuelve el indice siguiente (o el final si no cierra).
fn consume_raw_string(chars: &[char], start: usize, out: &mut String) -> Option<usize> {
    let (quote, hashes) = raw_string_prefix(chars, start)?;
    for &ch in &chars[start..=quote] {
        out.push(blank(ch));
    }
    let mut cursor = quote + 1;
    while cursor < chars.len() {
        if let Some(end) = raw_string_close(chars, cursor, hashes) {
            for &ch in &chars[cursor..end] {
                out.push(blank(ch));
            }
            return Some(end);
        }
        out.push(blank(chars[cursor]));
        cursor += 1;
    }
    Some(cursor)
}

/// Detecta el prefijo de un raw string y devuelve `(comilla, nº de #)`.
fn raw_string_prefix(chars: &[char], start: usize) -> Option<(usize, usize)> {
    let token_start = start == 0 || !is_ident_char(chars[start - 1]);
    let ch = chars[start];
    let next = chars.get(start + 1).copied();
    let r_pos = match (token_start, ch, next) {
        (true, 'r', _) => start,
        (true, 'b', Some('r')) => start + 1,
        _ => return None,
    };
    let mut hashes = 0usize;
    let mut cursor = r_pos + 1;
    while cursor < chars.len() && chars[cursor] == '#' {
        hashes += 1;
        cursor += 1;
    }
    (chars.get(cursor) == Some(&'"')).then_some((cursor, hashes))
}

/// Comprueba si en `quote` cierra un raw string con `hashes` almohadillas.
fn raw_string_close(chars: &[char], quote: usize, hashes: usize) -> Option<usize> {
    if chars.get(quote) != Some(&'"') {
        return None;
    }
    let mut end = quote + 1;
    let mut count = 0usize;
    while count < hashes && chars.get(end) == Some(&'#') {
        count += 1;
        end += 1;
    }
    (count == hashes).then_some(end)
}

/// Consume un comentario de linea `//...` hasta el salto de linea.
fn consume_line_comment(chars: &[char], start: usize, out: &mut String) -> usize {
    out.push_str("  ");
    let mut i = start + 2;
    while i < chars.len() && chars[i] != '\n' {
        out.push(' ');
        i += 1;
    }
    i
}

/// Consume un comentario de bloque (con anidamiento) `/* ... */`.
fn consume_block_comment(chars: &[char], start: usize, out: &mut String) -> usize {
    out.push_str("  ");
    let mut i = start + 2;
    let mut depth = 1usize;
    while i < chars.len() && depth > 0 {
        if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
            out.push_str("  ");
            depth += 1;
            i += 2;
        } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
            out.push_str("  ");
            depth -= 1;
            i += 2;
        } else {
            out.push(blank(chars[i]));
            i += 1;
        }
    }
    i
}

/// Consume un string `"..."` con escapes y devuelve el indice siguiente.
fn consume_string(chars: &[char], start: usize, out: &mut String) -> usize {
    out.push(' ');
    let mut i = start + 1;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' {
            out.push(' ');
            i += 1;
            if i < chars.len() {
                out.push(blank(chars[i]));
                i += 1;
            }
            continue;
        }
        if ch == '"' {
            out.push(' ');
            return i + 1;
        }
        out.push(blank(ch));
        i += 1;
    }
    i
}

/// Devuelve el indice siguiente al literal de caracter que empieza en `start`
/// (o `None` si es un lifetime/label).
fn char_literal_end(chars: &[char], start: usize) -> Option<usize> {
    let first = *chars.get(start + 1)?;
    if first == '\\' {
        let mut cursor = start + 2;
        while cursor < chars.len() && cursor <= start + 12 {
            if chars[cursor] == '\'' {
                return Some(cursor + 1);
            }
            if chars[cursor] == '\n' {
                return None;
            }
            cursor += 1;
        }
        return None;
    }
    if first != '\n' && chars.get(start + 2) == Some(&'\'') {
        return Some(start + 3);
    }
    None
}

/// Convierte un caracter en espacio preservando saltos de linea.
fn blank(ch: char) -> char {
    if ch == '\n' { '\n' } else { ' ' }
}

/// `true` si el caracter puede formar parte de un identificador Rust.
fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// `true` si la linea es un atributo `#[cfg(...)]` que contiene `test` (sin
/// contar `not(test)`).
fn is_test_cfg_attr(line: &str) -> bool {
    let trimmed = line.trim();
    let Some(rest) = trimmed.strip_prefix("#[cfg(") else {
        return false;
    };
    let Some(expr) = rest.strip_suffix(")]") else {
        return false;
    };
    if expr.trim_start().starts_with("not(") {
        return false;
    }
    expr.split(|ch: char| !is_ident_char(ch))
        .any(|token| token == "test")
}

/// Enmascara items completos precedidos por `#[cfg(...test...)]` conservando
/// el numero de lineas (cada linea enmascarada queda vacia).
fn mask_test_items(sanitized: &str) -> String {
    let lines: Vec<&str> = sanitized.split('\n').collect();
    let mut masked: Vec<String> = lines.iter().map(|line| (*line).to_string()).collect();
    let mut i = 0;
    while i < lines.len() {
        if !is_test_cfg_attr(lines[i]) {
            i += 1;
            continue;
        }
        let Some(item) = next_item_line(&lines, i + 1) else {
            break;
        };
        let end = test_item_end(&lines, item);
        for slot in masked.iter_mut().take(end + 1).skip(i) {
            slot.clear();
        }
        i = end + 1;
    }
    masked.join("\n")
}

/// Primera linea de item tras los atributos/comentarios/blancos.
fn next_item_line(lines: &[&str], from: usize) -> Option<usize> {
    let mut item = from;
    while item < lines.len() {
        let trimmed = lines[item].trim();
        if trimmed.is_empty()
            || trimmed.starts_with("#[")
            || trimmed.starts_with("//")
            || trimmed.starts_with("///")
        {
            item += 1;
        } else {
            return Some(item);
        }
    }
    None
}

/// Ultima linea (inclusive) del item que empieza en `item`.
fn test_item_end(lines: &[&str], item: usize) -> usize {
    let item_text = lines[item].trim();
    if !item_text.contains('{') && item_text.ends_with(';') {
        return item;
    }
    let mut depth = 0i64;
    let mut started = false;
    let mut end = item;
    for (offset, line) in lines.iter().enumerate().skip(item) {
        let opens = line.chars().filter(|ch| *ch == '{').count() as i64;
        let closes = line.chars().filter(|ch| *ch == '}').count() as i64;
        started |= opens > 0;
        depth += opens - closes;
        end = offset;
        if started && depth <= 0 {
            break;
        }
        if !started && line.trim().ends_with(';') {
            break;
        }
    }
    end
}
