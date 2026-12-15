//! Benchmarks macro públicos (SPEC-0234): plan dry-run, calibración A/A,
//! esquema de reporte y métricas de ingesta deterministas.

/// Lista de workloads de la suite macro.
pub const WORKLOADS: &[&str] = &[
    "oltp_speedtest1",
    "tpch_sf1_subset",
    "tpch_sf10_subset",
    "clickbench_subset",
    "ann_sift1m",
    "ann_glove100",
    "ingest_1m",
    "ldbc_lite",
];

/// Motores comparables en la misma máquina.
pub const ENGINES: &[&str] = &["ruscadb", "sqlite", "turso", "duckdb", "lancedb"];

/// Manifiesto JSON de un dry-run (sin red, sin ejecutar cargas).
pub fn dry_run_manifest() -> String {
    let workloads: Vec<String> = WORKLOADS.iter().map(|w| format!("\"{w}\"")).collect();
    let engines: Vec<String> = ENGINES.iter().map(|e| format!("\"{e}\"")).collect();
    format!(
        "{{\"dry_run\":true,\"workloads\":[{}],\"engines\":[{}],\"requires_network\":false}}",
        workloads.join(","),
        engines.join(",")
    )
}

/// Calibración A/A: `true` si la mediana de dos corridas idénticas no difiere
/// más de `max_relative_delta` (cero falsos positivos esperados).
pub fn aa_calibration(run_a: &[f64], run_b: &[f64], max_relative_delta: f64) -> bool {
    if run_a.is_empty() || run_b.is_empty() {
        return false;
    }
    let median = |values: &[f64]| -> f64 {
        let mut sorted = values.to_vec();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        sorted[sorted.len() / 2]
    };
    let a = median(run_a);
    let b = median(run_b);
    if a == 0.0 {
        return b == 0.0;
    }
    ((a - b) / a).abs() <= max_relative_delta
}

/// Métricas de ingesta: `(rows_per_sec, p50_ms, p99_ms)`.
pub fn ingest_metrics(latencies_ms: &[u64]) -> Option<(f64, f64, f64)> {
    if latencies_ms.is_empty() {
        return None;
    }
    let mut sorted = latencies_ms.to_vec();
    sorted.sort_unstable();
    let total: u64 = sorted.iter().sum();
    let rows_per_sec = if total == 0 {
        f64::INFINITY
    } else {
        (sorted.len() as f64 * 1000.0) / total as f64
    };
    let percentile = |p: f64| -> f64 {
        let index = ((sorted.len() as f64 * p).ceil() as usize)
            .saturating_sub(1)
            .min(sorted.len() - 1);
        sorted[index] as f64
    };
    Some((rows_per_sec, percentile(0.50), percentile(0.99)))
}

/// `true` si el JSON de reporte contiene los campos obligatorios.
pub fn validate_report_schema(json: &str) -> bool {
    ["hardware", "commit", "seed", "cv", "workload", "engine"]
        .iter()
        .all(|field| json.contains(&format!("\"{field}\"")))
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("root")
            .to_path_buf()
    }

    // @spec AC-0234-01
    #[test]
    fn test_ac_0234_01_macro_dry_run() {
        let manifest = dry_run_manifest();
        assert!(manifest.contains("\"dry_run\":true"));
        assert!(manifest.contains("\"requires_network\":false"));
        assert!(manifest.contains("ann_sift1m"));
        assert!(root().join("scripts/bench_compare.py").exists());
        let script = fs::read_to_string(root().join("scripts/bench_compare.py")).expect("script");
        assert!(script.contains("--dry-run"));
    }

    // @spec AC-0234-02
    #[test]
    fn test_ac_0234_02_aa_calibration() {
        let run = [10.0, 11.0, 12.0, 11.5, 10.5];
        assert!(aa_calibration(&run, &run, 0.05));
        let different = [20.0, 21.0, 22.0, 21.5, 20.5];
        assert!(!aa_calibration(&run, &different, 0.05));
    }

    // @spec AC-0234-03
    #[test]
    fn test_ac_0234_03_report_schema() {
        let report = "{\"workload\":\"inguess\",\"engine\":\"ruscadb\",\"hardware\":\"ci\",\"commit\":\"9d6fea5\",\"seed\":42,\"cv\":0.03}";
        assert!(validate_report_schema(report));
        assert!(!validate_report_schema("{\"workload\":\"x\"}"));
        assert!(root().join("benches/macro/README.md").exists());
    }

    // @spec AC-0234-04
    #[test]
    fn test_ac_0234_04_ingest_metrics() {
        let latencies: Vec<u64> = (1..=1000).collect();
        let (rps, p50, p99) = ingest_metrics(&latencies).expect("metrics");
        assert!(rps > 0.0);
        assert!(p50 > 0.0 && p99 >= p50);
        assert!(ingest_metrics(&[]).is_none());
    }
}
