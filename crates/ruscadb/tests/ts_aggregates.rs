//! Tests de aceptación de la feature `ts-aggregates` (SPEC-0145).

#![allow(clippy::expect_used)]

use ruscadb::ContinuousAggregate;

#[test] // @spec AC-0145-01
fn test_ac_0145_01_continuous_aggregate() {
    let agg = ContinuousAggregate::new("avg_1m", 60000);
    let points = vec![(0, 1.0), (1000, 2.0), (60000, 3.0), (61000, 4.0)];
    let result = agg.compute(&points);
    assert_eq!(result.len(), 2);
}

use ruscadb::{
    ColumnDef, ColumnType, Database, DbConfig, OhlcvAggregate, OhlcvPoint, OhlcvRetention,
    ScalarMap, ScalarValue,
};

fn bar(ts_ms: i64, open: f64, high: f64, low: f64, close: f64, volume: f64) -> OhlcvPoint {
    OhlcvPoint {
        ts_ms,
        open,
        high,
        low,
        close,
        volume,
    }
}

/// AC-0260-01: la ingesta incremental de barras OHLCV coincide con el calculo
/// batch y conserva volumen; tambien acepta filas de una tabla.
#[test]
// @spec AC-0260-01
fn test_ac_0260_01_ohlcv_matches_batch() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("ohlcv.db");
    let mut db = Database::open(DbConfig::new(&path, 64)).expect("open");
    db.create_ohlcv_aggregate("bars_1m", 60_000, OhlcvRetention::none())
        .expect("create aggregate");
    assert_eq!(
        db.ohlcv_aggregates(),
        vec!["bars_1m".to_string()],
        "la definicion queda registrada"
    );
    let points = vec![
        bar(0, 10.0, 12.0, 9.0, 11.0, 100.0),
        bar(30_000, 11.0, 15.0, 10.0, 14.0, 50.0),
        bar(60_000, 14.0, 16.0, 13.0, 15.0, 25.0),
    ];
    for point in &points {
        db.ingest_ohlcv("bars_1m", *point).expect("ingest");
    }
    let aggregate = db.ohlcv_aggregate("bars_1m").expect("query");
    let incremental = aggregate.snapshot();
    let batch = OhlcvAggregate::compute_batch(60_000, &points).expect("batch");
    assert_eq!(incremental, batch, "incremental == batch");
    assert_eq!(incremental.len(), 2);
    assert_eq!(incremental[0].0, 0);
    assert_eq!(
        incremental[0].1,
        ruscadb::OhlcvBucket {
            open: 10.0,
            high: 15.0,
            low: 9.0,
            close: 14.0,
            volume: 150.0,
            count: 2,
        }
    );
    assert_eq!(incremental[1].0, 60_000);
    assert_eq!(incremental[1].1.volume, 25.0);
    assert_eq!(incremental[1].1.count, 1);
    assert_eq!(aggregate.bucket_count(), 2);
    assert_eq!(aggregate.point_count(), 3);

    db.create_table(
        "bars_table",
        vec![
            ColumnDef {
                name: "ts".to_string(),
                col_type: ColumnType::Int,
            },
            ColumnDef {
                name: "open".to_string(),
                col_type: ColumnType::Float,
            },
            ColumnDef {
                name: "high".to_string(),
                col_type: ColumnType::Float,
            },
            ColumnDef {
                name: "low".to_string(),
                col_type: ColumnType::Float,
            },
            ColumnDef {
                name: "close".to_string(),
                col_type: ColumnType::Float,
            },
            ColumnDef {
                name: "volume".to_string(),
                col_type: ColumnType::Float,
            },
        ],
    )
    .expect("create table");
    for (ts, open, high, low, close, volume) in [
        (0_i64, 1.0, 2.0, 0.5, 1.5, 10.0),
        (10_000, 1.5, 3.0, 1.0, 2.5, 20.0),
    ] {
        let row = ScalarMap::from([
            ("ts".to_string(), ScalarValue::Int(ts)),
            ("open".to_string(), ScalarValue::Float(open)),
            ("high".to_string(), ScalarValue::Float(high)),
            ("low".to_string(), ScalarValue::Float(low)),
            ("close".to_string(), ScalarValue::Float(close)),
            ("volume".to_string(), ScalarValue::Float(volume)),
        ]);
        db.insert("bars_table", row).expect("insert bar");
    }
    db.create_ohlcv_aggregate("from_table", 60_000, OhlcvRetention::none())
        .expect("create table aggregate");
    let ingested = db
        .ingest_ohlcv_from_table("from_table", "bars_table")
        .expect("ingest from table");
    assert_eq!(ingested, 2);
    let from_table = db.ohlcv_aggregate("from_table").expect("query table agg");
    assert_eq!(
        from_table.snapshot()[0].1,
        ruscadb::OhlcvBucket {
            open: 1.0,
            high: 3.0,
            low: 0.5,
            close: 2.5,
            volume: 30.0,
            count: 2,
        }
    );
    assert!(db.drop_ohlcv_aggregate("bars_1m").expect("drop"));
    assert!(!db.drop_ohlcv_aggregate("bars_1m").expect("drop twice"));
}
