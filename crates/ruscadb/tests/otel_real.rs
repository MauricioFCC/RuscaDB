//! Tests de aceptación de la feature `otel-real` (SPEC-0155).

#![cfg(feature = "otel-real")]
#![allow(clippy::expect_used)]

use ruscadb::OtelRealExporter;

#[test] // @spec AC-0155-01
fn test_ac_0155_01_otel_real_span() {
    let exporter = OtelRealExporter::new();
    let json = exporter.export_span("abc", "def", "query");
    assert!(json.contains("\"trace_id\":\"abc\""));
}

use std::collections::BTreeMap;

use ruscadb::{
    ColumnDef, ColumnType, Database, DbConfig, ScalarMap, ScalarValue, SloGate, SloVerdict,
    SpanCollector,
};

fn create_span_table(db: &mut Database) {
    db.create_table(
        "items",
        vec![
            ColumnDef {
                name: "id".to_string(),
                col_type: ColumnType::Int,
            },
            ColumnDef {
                name: "name".to_string(),
                col_type: ColumnType::Text,
            },
        ],
    )
    .expect("create_table");
}

fn span_row(id: i64, name: &str) -> ScalarMap {
    ScalarMap::from([
        ("id".to_string(), ScalarValue::Int(id)),
        ("name".to_string(), ScalarValue::Text(name.to_string())),
    ])
}

/// AC-0256-01: sin configuracion OTLP el exporter no emite y el comportamiento
/// previo de la base no cambia.
#[test]
// @spec AC-0256-01
fn test_ac_0256_01_default_exporter_is_noop() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("noop.db");
    let mut db = Database::open(DbConfig::new(&path, 64)).expect("open");
    assert!(db.span_handle().is_none(), "collector OFF por defecto");
    create_span_table(&mut db);
    db.insert("items", span_row(1, "uno")).expect("insert");
    let rows = db.execute("SELECT * FROM items").expect("query");
    assert_eq!(rows.len(), 1);
    db.close().expect("close");
    let reopened = Database::open(DbConfig::new(&path, 64)).expect("reopen");
    assert!(reopened.span_handle().is_none());
    assert_eq!(reopened.audit_trail().len(), 0);
}

/// AC-0256-02: con buffer habilitado, open/insert/query/close generan spans
/// con trace_id/span_id/duracion/atributos y export OTLP; el tope descarta.
#[test]
// @spec AC-0256-02
fn test_ac_0256_02_span_collector_records_operations() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("spans.db");
    let config = DbConfig::new(&path, 64);
    let (mut db, handle) = Database::open_with_spans(config, 128).expect("open_with_spans");
    create_span_table(&mut db);
    db.insert("items", span_row(1, "uno")).expect("insert");
    db.execute("SELECT * FROM items").expect("query");
    db.close().expect("close");
    let spans = handle.lock().expect("lock").spans().to_vec();
    let names: Vec<&str> = spans.iter().map(|span| span.name.as_str()).collect();
    for operation in ["open", "insert", "query", "close"] {
        assert!(
            names.contains(&operation),
            "falta span '{operation}': {names:?}"
        );
    }
    for span in &spans {
        assert_eq!(span.trace_id.len(), 16, "trace_id hex de 16");
        assert_eq!(span.span_id.len(), 16, "span_id hex de 16");
        assert_eq!(
            span.attributes.get("operation").map(String::as_str),
            Some(span.name.as_str())
        );
    }
    let payload = handle.lock().expect("lock").export_otlp("ruscadb-test");
    assert!(payload.contains("\"resourceSpans\""));
    assert!(payload.contains("\"service.name\""));
    assert!(payload.contains("\"ruscadb-test\""));
    assert!(payload.contains("\"traceId\":\"7a3f9c2b1e4d4a10\""));
    assert!(payload.contains("\"name\":\"insert\""));

    let mut collector = SpanCollector::new(2);
    assert!(collector.record("a", 1, BTreeMap::new()));
    assert!(collector.record("b", 2, BTreeMap::new()));
    assert!(!collector.record("c", 3, BTreeMap::new()));
    assert_eq!(collector.spans().len(), 2);
    assert_eq!(collector.dropped(), 1);
    assert_eq!(collector.drain().len(), 2);
}

/// AC-0256-03: el SLO gate evalua p99 y tasa de error de forma determinista.
#[test]
// @spec AC-0256-03
fn test_ac_0256_03_slo_gate_verdict() {
    let gate = SloGate {
        max_p99_ms: 50,
        max_error_rate: 0.05,
    };
    let fast = vec![10u64; 100];
    let ok = vec![true; 100];
    let pass = gate.evaluate(&fast, &ok);
    assert!(pass.is_pass(), "debe cumplir: {pass:?}");
    match pass {
        SloVerdict::Pass { p99_ms, error_rate } => {
            assert_eq!(p99_ms, 10);
            assert!(error_rate.abs() < f64::EPSILON);
        }
        SloVerdict::Fail { reason, .. } => panic!("inesperado fail: {reason}"),
    }
    let mut slow = vec![10u64; 90];
    slow.extend(std::iter::repeat_n(200u64, 10));
    let fail_latency = gate.evaluate(&slow, &ok);
    assert!(!fail_latency.is_pass());
    match fail_latency {
        SloVerdict::Fail { p99_ms, reason, .. } => {
            assert_eq!(p99_ms, 200);
            assert!(reason.contains("p99"), "{reason}");
        }
        SloVerdict::Pass { .. } => panic!("debia fallar por p99"),
    }
    let mut errors = vec![true; 100];
    for outcome in errors.iter_mut().take(10) {
        *outcome = false;
    }
    let fail_errors = gate.evaluate(&fast, &errors);
    assert!(!fail_errors.is_pass());
    match fail_errors {
        SloVerdict::Fail {
            reason, error_rate, ..
        } => {
            assert!((error_rate - 0.1).abs() < 1e-9);
            assert!(reason.contains("error_rate"), "{reason}");
        }
        SloVerdict::Pass { .. } => panic!("debia fallar por tasa de error"),
    }
}
