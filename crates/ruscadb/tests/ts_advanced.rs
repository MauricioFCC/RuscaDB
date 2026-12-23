//! Tests de aceptación de la feature `ts-advanced` (SPEC-0118).

#![allow(clippy::expect_used)]

use ruscadb::Downsampler;

#[test] // @spec AC-0118-01
fn test_ac_0118_01_downsample() {
    let values = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
    let down = Downsampler::downsample(&values, 2);
    assert_eq!(down.len(), 3);
}

use ruscadb::{Database, DbConfig, OhlcvPoint, OhlcvRetention};

fn ts_bar(ts_ms: i64, open: f64, high: f64, low: f64, close: f64, volume: f64) -> OhlcvPoint {
    OhlcvPoint {
        ts_ms,
        open,
        high,
        low,
        close,
        volume,
    }
}

/// AC-0260-02: la retencion/downsampling comprime buckets antiguos y deja
/// intactos los nuevos; el default es no borrar.
#[test]
// @spec AC-0260-02
fn test_ac_0260_02_retention_downsample_policy() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("retention.db");
    let mut db = Database::open(DbConfig::new(&path, 64)).expect("open");
    let retention = OhlcvRetention {
        ttl_ms: Some(6_000),
        downsample_window: 2,
        downsample_threshold_ms: Some(3_000),
    };
    db.create_ohlcv_aggregate("bars", 1_000, retention)
        .expect("create aggregate");
    let points = vec![
        ts_bar(0, 1.0, 2.0, 0.5, 1.5, 10.0),
        ts_bar(1_000, 1.5, 3.0, 1.0, 2.5, 20.0),
        ts_bar(2_000, 2.5, 4.0, 2.0, 3.5, 30.0),
        ts_bar(3_000, 3.5, 5.0, 3.0, 4.5, 40.0),
        ts_bar(8_000, 10.0, 11.0, 9.0, 10.5, 5.0),
        ts_bar(9_000, 10.5, 12.0, 10.0, 11.5, 6.0),
    ];
    db.ingest_ohlcv_points("bars", &points)
        .expect("ingest points");
    let report = db.compact_ohlcv("bars", 10_000).expect("compact");
    assert_eq!(report.expired, 4, "cuatro buckets vencidos por TTL");
    assert_eq!(report.compacted, 2, "dos buckets de detalle eliminados");
    assert_eq!(report.remaining, 4);
    let snapshot = db.ohlcv_aggregate("bars").expect("query").snapshot();
    assert_eq!(snapshot.len(), 4);
    assert_eq!(snapshot[0].0, 0);
    assert_eq!(
        snapshot[0].1,
        ruscadb::OhlcvBucket {
            open: 1.0,
            high: 3.0,
            low: 0.5,
            close: 2.5,
            volume: 30.0,
            count: 2,
        }
    );
    assert_eq!(snapshot[1].0, 2_000);
    assert_eq!(
        snapshot[1].1,
        ruscadb::OhlcvBucket {
            open: 2.5,
            high: 5.0,
            low: 2.0,
            close: 4.5,
            volume: 70.0,
            count: 2,
        }
    );
    assert_eq!(snapshot[2].0, 8_000);
    assert_eq!(
        snapshot[2].1,
        ruscadb::OhlcvBucket {
            open: 10.0,
            high: 11.0,
            low: 9.0,
            close: 10.5,
            volume: 5.0,
            count: 1,
        }
    );
    assert_eq!(snapshot[3].0, 9_000);
    assert_eq!(snapshot[3].1.volume, 6.0);

    // Default: sin retencion no se borra ni comprime nada.
    db.create_ohlcv_aggregate("keep", 1_000, OhlcvRetention::none())
        .expect("create keep");
    db.ingest_ohlcv("keep", ts_bar(0, 1.0, 2.0, 0.5, 1.5, 1.0))
        .expect("ingest keep");
    let keep_report = db.compact_ohlcv("keep", 1_000_000).expect("compact keep");
    assert_eq!(keep_report.expired, 0);
    assert_eq!(keep_report.compacted, 0);
    assert_eq!(keep_report.remaining, 1);

    // TTL puro sin downsampling elimina los vencidos.
    db.create_ohlcv_aggregate("expire", 1_000, OhlcvRetention::ttl(1_000))
        .expect("create expire");
    db.ingest_ohlcv_points(
        "expire",
        &[
            ts_bar(0, 1.0, 2.0, 0.5, 1.5, 1.0),
            ts_bar(5_000, 2.0, 3.0, 1.5, 2.5, 2.0),
        ],
    )
    .expect("ingest expire");
    let expire_report = db.compact_ohlcv("expire", 6_000).expect("compact expire");
    assert_eq!(expire_report.expired, 1);
    assert_eq!(expire_report.remaining, 1);
    assert_eq!(
        db.ohlcv_aggregate("expire").expect("query").snapshot()[0].0,
        5_000
    );
}

/// AC-0260-03: los buckets y el estado de retencion sobreviven al reopen.
#[test]
// @spec AC-0260-03
fn test_ac_0260_03_aggregate_survives_reopen() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("persist.db");
    let retention = OhlcvRetention::ttl(5_000).with_downsample(2, 1_000);
    let points = vec![
        ts_bar(0, 1.0, 2.0, 0.5, 1.5, 10.0),
        ts_bar(1_000, 1.5, 3.0, 1.0, 2.5, 20.0),
        ts_bar(8_000, 5.0, 6.0, 4.5, 5.5, 30.0),
        ts_bar(9_000, 5.5, 7.0, 5.0, 6.5, 40.0),
    ];
    let (before, before_report) = {
        let mut db = Database::open(DbConfig::new(&path, 64)).expect("open");
        db.create_ohlcv_aggregate("stream", 1_000, retention)
            .expect("create aggregate");
        db.ingest_ohlcv_points("stream", &points)
            .expect("ingest points");
        let report = db.compact_ohlcv("stream", 10_000).expect("compact");
        let aggregate = db.ohlcv_aggregate("stream").expect("query");
        db.close().expect("close");
        (aggregate, report)
    };
    assert_eq!(before_report.expired, 2);
    let sidecar = path.with_extension("ts_ohlcv.json");
    assert!(sidecar.exists(), "el sidecar versionado debe persistir");
    let text = std::fs::read_to_string(&sidecar).expect("read sidecar");
    assert!(
        text.contains("\"version\": 1"),
        "version de esquema: {text}"
    );
    let reopened = Database::open(DbConfig::new(&path, 64)).expect("reopen");
    assert_eq!(
        reopened.ohlcv_aggregates(),
        vec!["stream".to_string()],
        "la definicion sobrevive al reopen"
    );
    let after = reopened
        .ohlcv_aggregate("stream")
        .expect("query after reopen");
    assert_eq!(after.retention, retention, "la retencion persiste");
    assert_eq!(after, before, "buckets persistidos identicos al reopen");
    assert_eq!(after.snapshot().len(), 3);
}
