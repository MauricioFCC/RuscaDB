#![allow(clippy::collapsible_if)]
//! Almacenamiento HTAP columnar (SPEC-0241): zone maps, bloom filters, FSST
//! strings y compatibilidad con formato fila previo.

use std::collections::{BTreeMap, BTreeSet};

/// Zone map min/max/nulos de una columna entera.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZoneMap {
    /// Mínimo no nulo.
    pub min: i64,
    /// Máximo no nulo.
    pub max: i64,
    /// Número de nulos.
    pub nulls: usize,
}

impl ZoneMap {
    /// Construye el zone map de una columna.
    pub fn from_values(values: &[i64]) -> Self {
        let mut min = i64::MAX;
        let mut max = i64::MIN;
        for value in values {
            min = min.min(*value);
            max = max.max(*value);
        }
        if values.is_empty() {
            return Self {
                min: i64::MIN,
                max: i64::MAX,
                nulls: 1,
            };
        }
        Self { min, max, nulls: 0 }
    }

    /// `true` si el rango consultado se solapa con el segmento.
    pub fn overlaps(&self, low: i64, high: i64) -> bool {
        if self.nulls > 0 && self.min == i64::MIN && self.max == i64::MAX {
            return true;
        }
        !(high < self.min || low > self.max)
    }
}

/// Segmento columnar inmutable con zone maps y filas `id -> valores`.
#[derive(Debug, Clone, Default)]
pub struct ColumnarSegment {
    /// Filas por id con columnas enteras.
    pub rows: BTreeMap<u64, BTreeMap<String, i64>>,
    /// Zone maps por columna.
    pub zones: BTreeMap<String, ZoneMap>,
}

impl ColumnarSegment {
    /// Crea un segmento desde filas `id -> (col -> valor)`.
    pub fn new(rows: Vec<(u64, BTreeMap<String, i64>)>) -> Self {
        let mut map = BTreeMap::new();
        let mut columns: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        for (id, row) in rows {
            for (column, value) in &row {
                columns.entry(column.clone()).or_default().push(*value);
            }
            map.insert(id, row);
        }
        let zones = columns
            .into_iter()
            .map(|(column, values)| (column, ZoneMap::from_values(&values)))
            .collect();
        Self { rows: map, zones }
    }
}

/// Escanea segmentos podando por zone maps; devuelve `(ids, segmentos_visitados)`.
pub fn scan_range(
    segments: &[ColumnarSegment],
    column: &str,
    low: i64,
    high: i64,
) -> (BTreeSet<u64>, usize) {
    let mut ids = BTreeSet::new();
    let mut visited = 0usize;
    for segment in segments {
        let Some(zone) = segment.zones.get(column) else {
            continue;
        };
        if !zone.overlaps(low, high) {
            continue;
        }
        visited += 1;
        for (id, row) in &segment.rows {
            if let Some(value) = row.get(column) {
                if *value >= low && *value <= high {
                    ids.insert(*id);
                }
            }
        }
    }
    (ids, visited)
}

/// Bloom filter determinista (sin falsos negativos).
#[derive(Debug, Clone)]
pub struct BloomFilter {
    bits: Vec<u64>,
    num_bits: usize,
    hashes: u32,
}

fn mix_hash(value: &str, seed: u64) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64 ^ seed;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

impl BloomFilter {
    /// Crea un filtro con `items` y tasa de falsos positivos ~`fpp`.
    pub fn new(items: usize, fpp: f64) -> Self {
        let bits_needed = ((items.max(1) as f64) * (-fpp.max(1e-9).ln()) / (2f64.ln())).ceil();
        let num_bits = (bits_needed as usize).max(64);
        let hashes = ((num_bits as f64 / items.max(1) as f64) * 2f64.ln()).ceil() as u32;
        Self {
            bits: vec![0u64; num_bits.div_ceil(64)],
            num_bits,
            hashes: hashes.clamp(1, 8),
        }
    }

    /// Inserta un valor.
    pub fn insert(&mut self, value: &str) {
        for seed in 0..u64::from(self.hashes) {
            let index = (mix_hash(value, seed) as usize) % self.num_bits;
            self.bits[index / 64] |= 1u64 << (index % 64);
        }
    }

    /// Consulta (puede haber falsos positivos, nunca falsos negativos).
    pub fn contains(&self, value: &str) -> bool {
        (0..u64::from(self.hashes)).all(|seed| {
            let index = (mix_hash(value, seed) as usize) % self.num_bits;
            (self.bits[index / 64] & (1u64 << (index % 64))) != 0
        })
    }
}

/// Compresión FSST-lite: diccionario de bigramas + literales escapados.
pub fn fsst_compress(dictionary: &[String], values: &[String]) -> Vec<u8> {
    let mut codes: BTreeMap<[u8; 2], u8> = BTreeMap::new();
    for (index, token) in dictionary.iter().take(15).enumerate() {
        let bytes = token.as_bytes();
        if bytes.len() == 2 {
            codes.insert([bytes[0], bytes[1]], index as u8);
        }
    }
    let mut out = Vec::new();
    out.push(dictionary.len().min(15) as u8);
    for token in dictionary.iter().take(15) {
        let bytes = token.as_bytes();
        out.push(bytes.len() as u8);
        out.extend_from_slice(bytes);
    }
    out.extend_from_slice(&(values.len() as u32).to_le_bytes());
    for value in values {
        let bytes = value.as_bytes();
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        let mut i = 0usize;
        while i < bytes.len() {
            if i + 1 < bytes.len() {
                if let Some(code) = codes.get(&[bytes[i], bytes[i + 1]]) {
                    out.push(0x80 | code);
                    i += 2;
                    continue;
                }
            }
            if bytes[i] >= 0x80 {
                out.push(0x7F);
            }
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

/// Descomprime el formato FSST-lite de forma exacta.
pub fn fsst_decompress(encoded: &[u8]) -> Result<Vec<String>, String> {
    let mut offset = 0usize;
    let dict_len = *encoded.first().ok_or("fsst: vacio")? as usize;
    offset += 1;
    let mut dictionary: Vec<Vec<u8>> = Vec::new();
    for _ in 0..dict_len {
        let len = *encoded.get(offset).ok_or("fsst: dict len")? as usize;
        offset += 1;
        let end = offset + len;
        let token = encoded.get(offset..end).ok_or("fsst: dict token")?.to_vec();
        dictionary.push(token);
        offset = end;
    }
    let count = u32::from_le_bytes(
        encoded
            .get(offset..offset + 4)
            .ok_or("fsst: count")?
            .try_into()
            .map_err(|_| "fsst count")?,
    ) as usize;
    offset += 4;
    let mut values = Vec::with_capacity(count);
    for _ in 0..count {
        let len = u32::from_le_bytes(
            encoded
                .get(offset..offset + 4)
                .ok_or("fsst: len")?
                .try_into()
                .map_err(|_| "fsst len")?,
        ) as usize;
        offset += 4;
        let mut raw = Vec::new();
        while raw.len() < len {
            let byte = *encoded.get(offset).ok_or("fsst: byte")?;
            offset += 1;
            if byte == 0x7F {
                let literal = *encoded.get(offset).ok_or("fsst: literal")?;
                offset += 1;
                raw.push(literal);
            } else if byte >= 0x80 {
                let code = (byte & 0x7F) as usize;
                let token = dictionary.get(code).ok_or("fsst: code")?;
                raw.extend_from_slice(token);
            } else {
                raw.push(byte);
            }
        }
        values.push(String::from_utf8(raw).map_err(|e| format!("fsst utf8: {e}"))?);
    }
    Ok(values)
}

/// Diagnóstico de compatibilidad: lee filas del formato v1 legado
/// (`col=entero` por línea) o del formato v2 `RCOL1`.
pub fn read_table_any_version(bytes: &[u8]) -> Result<Vec<(String, i64)>, String> {
    if bytes.starts_with(b"RCOL1") {
        let text = std::str::from_utf8(&bytes[5..]).map_err(|e| format!("rcol1 utf8: {e}"))?;
        let mut out = Vec::new();
        for line in text.lines() {
            if let Some((col, value)) = line.split_once('=') {
                let parsed: i64 = value.parse().map_err(|_| "rcol1 valor".to_string())?;
                out.push((col.to_string(), parsed));
            }
        }
        return Ok(out);
    }
    let text = std::str::from_utf8(bytes).map_err(|e| format!("legacy utf8: {e}"))?;
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some((col, value)) = line.split_once('=') {
            let parsed: i64 = value.parse().map_err(|_| "legacy valor".to_string())?;
            out.push((col.to_string(), parsed));
        }
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    // @spec AC-0241-01
    #[test]
    fn test_ac_0241_01_zone_map_pruning() {
        let mut segments = Vec::new();
        for seg in 0..10i64 {
            let mut rows = Vec::new();
            for offset in 0..100i64 {
                let id = (seg * 100 + offset) as u64;
                let mut row = BTreeMap::new();
                row.insert("v".to_string(), seg * 100 + offset);
                rows.push((id, row));
            }
            segments.push(ColumnarSegment::new(rows));
        }
        let (ids, visited) = scan_range(&segments, "v", 450, 460);
        assert_eq!(ids.len(), 11);
        assert!(visited <= 2, "segmentos visitados {visited} de 10");
        let oracle: BTreeSet<u64> = (0..1000u64).filter(|id| *id >= 450 && *id <= 460).collect();
        assert_eq!(ids, oracle);
    }

    // @spec AC-0241-02
    #[test]
    fn test_ac_0241_02_fsst_exact_roundtrip() {
        let dictionary: Vec<String> = vec![
            "th".into(),
            "he".into(),
            "er".into(),
            "in".into(),
            "an".into(),
            "re".into(),
        ];
        let values: Vec<String> = vec!["the-transformer-engine-animation".to_string(); 500];
        let raw_bytes: usize = values.iter().map(String::len).sum();
        let encoded = fsst_compress(&dictionary, &values);
        assert!(
            encoded.len() < raw_bytes,
            "ratio {} < {}",
            encoded.len(),
            raw_bytes
        );
        let decoded = fsst_decompress(&encoded).expect("decode");
        assert_eq!(decoded, values);
    }

    // @spec AC-0241-03
    #[test]
    fn test_ac_0241_03_bloom_filter_no_false_negatives() {
        let mut bloom = BloomFilter::new(1000, 0.01);
        for i in 0..1000u64 {
            bloom.insert(&format!("valor-{i}"));
        }
        for i in 0..1000u64 {
            assert!(
                bloom.contains(&format!("valor-{i}")),
                "falso negativo en {i}"
            );
        }
        let mut false_positives = 0;
        for i in 0..1000u64 {
            if bloom.contains(&format!("ausente-{i}")) {
                false_positives += 1;
            }
        }
        assert!(
            false_positives < 300,
            "fpp controlada: {false_positives}/1000"
        );
    }

    // @spec AC-0241-04
    #[test]
    fn test_ac_0241_04_backward_format_compat() {
        let legacy = b"id=1\nv=42\n";
        assert_eq!(
            read_table_any_version(legacy).expect("legacy"),
            vec![("id".to_string(), 1), ("v".to_string(), 42)]
        );
        let v2 = b"RCOL1id=1\nv=42\n";
        assert_eq!(
            read_table_any_version(v2).expect("v2"),
            read_table_any_version(legacy).unwrap()
        );
    }
}
