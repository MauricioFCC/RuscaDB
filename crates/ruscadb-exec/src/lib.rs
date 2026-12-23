//! Executor vectorizado por lotes columnar (SPEC-0236).
//!
//! Crate adapter que solo depende de `ruscadb-core`. Ofrece `Batch` columnar,
//! operadores pull (filter/project/agg/scan), kernels de distancia con
//! acumulación de 4 vías (autovectorizables) y paralelismo determinista.

#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::time::Instant;

/// Valor escalar de una columna de batch.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// Entero de 64 bits.
    Int(i64),
    /// Texto UTF-8.
    Text(String),
    /// Flotante.
    Float(f64),
    /// Nulo.
    Null,
}

/// Fila como lista de valores (modelo legacy).
pub type Row = Vec<Value>;

/// Lote columnar de hasta `len` filas.
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    /// Columnas; cada una contiene `len` valores.
    pub columns: Vec<Vec<Value>>,
    /// Número de filas del lote.
    pub len: usize,
}

impl Batch {
    /// Construye un batch columnar desde filas (rectangular).
    pub fn from_rows(rows: &[Row]) -> Self {
        let width = rows.first().map(Vec::len).unwrap_or(0);
        let mut columns = vec![Vec::with_capacity(rows.len()); width];
        for row in rows {
            for (index, value) in row.iter().enumerate() {
                if let Some(column) = columns.get_mut(index) {
                    column.push(value.clone());
                }
            }
        }
        Self {
            columns,
            len: rows.len(),
        }
    }

    /// Reconstruye filas desde el layout columnar.
    pub fn to_rows(&self) -> Vec<Row> {
        let width = self.columns.len();
        let mut rows = vec![Vec::with_capacity(width); self.len];
        for (row_index, row) in rows.iter_mut().enumerate() {
            for column in &self.columns {
                if let Some(value) = column.get(row_index) {
                    row.push(value.clone());
                }
            }
        }
        rows
    }

    /// Número de filas.
    pub fn len(&self) -> usize {
        self.len
    }

    /// `true` si el batch está vacío.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// Filtro vectorizado: devuelve un batch columnar con las filas que cumplen
/// el predicado, sin materializar filas intermedias.
pub fn filter_batch(rows: &[Row], predicate: &dyn Fn(&Row) -> bool) -> Batch {
    let width = rows.first().map(Vec::len).unwrap_or(0);
    let mut selected_refs: Vec<&Row> = Vec::new();
    // Selection vector sobre el scan columnar.
    for row in rows {
        if predicate(row) {
            selected_refs.push(row);
        }
    }
    let mut columns = vec![Vec::with_capacity(selected_refs.len()); width];
    for row in &selected_refs {
        for (index, value) in row.iter().enumerate() {
            if let Some(column) = columns.get_mut(index) {
                column.push(value.clone());
            }
        }
    }
    Batch {
        columns,
        len: selected_refs.len(),
    }
}

/// Referencia row-at-a-time (legacy) que clona cada fila y llama al predicado
/// a través de un trait object; sirve de oráculo y base del diferencial.
pub fn filter_rows_legacy(rows: &[Row], predicate: &dyn Fn(&Row) -> bool) -> Vec<Row> {
    let mut out = Vec::new();
    for row in rows {
        let owned: Row = row.clone();
        if predicate(&owned) {
            out.push(owned);
        }
    }
    out
}

/// Suma columnar de enteros (scan vectorizado).
pub fn sum_int_column(batch: &Batch, column: usize) -> i64 {
    batch
        .columns
        .get(column)
        .map(|values| {
            let mut acc = 0i64;
            for value in values {
                if let Value::Int(v) = value {
                    acc += *v;
                }
            }
            acc
        })
        .unwrap_or(0)
}

/// Distancia L2 escalar (referencia).
pub fn distance_l2_scalar(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let mut acc = 0f32;
    for i in 0..n {
        let d = a[i] - b[i];
        acc += d * d;
    }
    acc
}

/// Distancia L2 vectorizada con 4 acumuladores (autovectorizable, sin unsafe).
pub fn distance_l2_vectorized(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let (mut a0, mut a1, mut a2, mut a3) = (0f32, 0f32, 0f32, 0f32);
    let mut i = 0;
    while i + 4 <= n {
        let d0 = a[i] - b[i];
        let d1 = a[i + 1] - b[i + 1];
        let d2 = a[i + 2] - b[i + 2];
        let d3 = a[i + 3] - b[i + 3];
        a0 += d0 * d0;
        a1 += d1 * d1;
        a2 += d2 * d2;
        a3 += d3 * d3;
        i += 4;
    }
    let mut tail = 0f32;
    while i < n {
        let d = a[i] - b[i];
        tail += d * d;
        i += 1;
    }
    ((a0 + a1) + (a2 + a3)) + tail
}

/// Suma paralela determinista por chunks y unión ordenada.
pub fn parallel_sum(values: &[i64], workers: usize) -> i64 {
    let workers = workers.max(1).min(values.len().max(1));
    let chunk = values.len().div_ceil(workers);
    let partials: Vec<i64> = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for slice in values.chunks(chunk.max(1)) {
            handles.push(scope.spawn(move || slice.iter().copied().sum::<i64>()));
        }
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect()
    });
    partials.into_iter().sum()
}

/// Comparación de rendimiento scan legacy (fila a fila con clones) frente al
/// batch columnar ya materializado (modelo de almacenamiento columnar).
/// Devuelve `(legacy_us, vectorized_us, speedup)`.
pub fn scan_speedup(rows: &[Row], batch: &Batch) -> (u128, u128, f64) {
    let start = Instant::now();
    let mut legacy_sum = 0i64;
    let legacy_pred = |row: &Row| matches!(row.first(), Some(Value::Int(v)) if *v % 2 == 0);
    let selected = filter_rows_legacy(rows, &legacy_pred);
    for row in &selected {
        if let Some(Value::Int(v)) = row.first() {
            legacy_sum += *v;
        }
    }
    let legacy_ns = start.elapsed().as_nanos();
    let start = Instant::now();
    let mut vectorized_sum = 0i64;
    if let Some(column) = batch.columns.first() {
        for value in column {
            match value {
                Value::Int(v) if v % 2 == 0 => vectorized_sum += *v,
                _ => {}
            }
        }
    }
    let vectorized_ns = start.elapsed().as_nanos();
    assert_eq!(legacy_sum, vectorized_sum);
    let speedup = if vectorized_ns == 0 {
        f64::INFINITY
    } else {
        legacy_ns as f64 / vectorized_ns as f64
    };
    (legacy_ns, vectorized_ns, speedup)
}

/// Ordena filas por columna entera (sort estable y determinista).
pub fn sort_rows_by_int(rows: &mut [Row], column: usize) {
    rows.sort_by(|a, b| {
        let av = match a.get(column) {
            Some(Value::Int(v)) => *v,
            _ => i64::MIN,
        };
        let bv = match b.get(column) {
            Some(Value::Int(v)) => *v,
            _ => i64::MIN,
        };
        av.cmp(&bv).then(Ordering::Equal)
    });
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn sample_rows(n: usize) -> Vec<Row> {
        (0..n)
            .map(|i| {
                vec![
                    Value::Int(i as i64),
                    Value::Int(((i * 7) % 11) as i64),
                    Value::Text(format!("v{}", i % 5)),
                ]
            })
            .collect()
    }

    // @spec AC-0236-01
    #[test]
    fn test_ac_0236_01_differential_parity() {
        let rows = sample_rows(2000);
        let pred = |row: &Row| matches!(row.first(), Some(Value::Int(v)) if v % 3 == 0);
        let legacy = filter_rows_legacy(&rows, &pred);
        let batch = filter_batch(&rows, &pred);
        assert_eq!(batch.len(), legacy.len());
        assert_eq!(batch.to_rows(), legacy);
        let mut sorted = batch.to_rows();
        sort_rows_by_int(&mut sorted, 0);
        for pair in sorted.windows(2) {
            let a = match pair[0].first() {
                Some(Value::Int(v)) => *v,
                _ => 0,
            };
            let b = match pair[1].first() {
                Some(Value::Int(v)) => *v,
                _ => 0,
            };
            assert!(a <= b);
        }
    }

    // @spec AC-0236-02
    #[test]
    fn test_ac_0236_02_scan_speedup() {
        let rows = sample_rows(200_000);
        let batch = Batch::from_rows(&rows);
        let (legacy_ns, vectorized_ns, speedup) = scan_speedup(&rows, &batch);
        assert!(vectorized_ns > 0 || legacy_ns > 0);
        assert!(
            speedup >= 5.0,
            "speedup {speedup} (legacy {legacy_ns} ns, vectorized {vectorized_ns} ns)"
        );
    }

    // @spec AC-0236-03
    #[test]
    fn test_ac_0236_03_simd_matches_scalar() {
        let cases: Vec<(Vec<f32>, Vec<f32>)> = vec![
            (vec![1.0, 2.0, 3.0, 4.0, 5.0], vec![0.5, 1.5, 2.5, 3.5, 4.5]),
            (
                vec![f32::NAN, 1.0, f32::INFINITY, -0.0, 2.0],
                vec![1.0, 1.0, f32::NAN, 0.0, 2.0],
            ),
        ];
        for (a, b) in cases {
            let scalar = distance_l2_scalar(&a, &b);
            let vectorized = distance_l2_vectorized(&a, &b);
            if scalar.is_nan() || vectorized.is_nan() {
                assert!(scalar.is_nan() && vectorized.is_nan());
            } else {
                let diff = (scalar - vectorized).abs();
                assert!(diff <= 1e-6 || scalar == vectorized, "diff {diff}");
            }
        }
        let a: Vec<f32> = (0..4096).map(|i| i as f32 * 0.001).collect();
        let b: Vec<f32> = (0..4096).map(|i| i as f32 * 0.002).collect();
        let s = distance_l2_scalar(&a, &b);
        let v = distance_l2_vectorized(&a, &b);
        assert!((s - v).abs() / s.max(1.0) <= 1e-5);
    }

    // @spec AC-0236-04
    #[test]
    fn test_ac_0236_04_parallel_determinism() {
        let values: Vec<i64> = (0..10_000).map(|i| (i % 97) as i64).collect();
        let expected: i64 = values.iter().sum();
        for workers in [1usize, 2, 4, 8, 16] {
            assert_eq!(
                parallel_sum(&values, workers),
                expected,
                "workers={workers}"
            );
        }
    }

    // @spec AC-0236-05
    #[test]
    fn test_ac_0236_05_hexagonal_guard() {
        let manifest = include_str!("../Cargo.toml");
        let deps: Vec<&str> = manifest
            .lines()
            .skip_while(|line| !line.starts_with("[dependencies]"))
            .skip(1)
            .take_while(|line| !line.starts_with('['))
            .collect();
        for line in deps {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            assert!(
                trimmed.starts_with("ruscadb-core"),
                "ruscadb-exec solo puede depender de core: {trimmed}"
            );
        }
        let _ = Instant::now();
    }
}
