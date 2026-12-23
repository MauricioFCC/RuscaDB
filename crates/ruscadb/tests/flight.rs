//! Tests de aceptación de Arrow Flight (SPEC-0219).
#![cfg(feature = "arrow-flight")]
#![allow(clippy::expect_used)]

use std::sync::Arc;

use arrow::array::{Int64Array, StringArray};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use arrow_flight::encode::FlightDataEncoderBuilder;
use arrow_flight::{FlightClient, FlightDescriptor};
use futures::TryStreamExt;
use ruscadb::{ColumnDef, ColumnType, Database, DbConfig, FlightConfig, FlightServer};
use tokio::net::TcpListener;

fn setup(path: &std::path::Path) -> Database {
    let mut db = Database::open(DbConfig::new(path, 64)).expect("open");
    db.create_table(
        "t",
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
    .expect("create t");
    db.create_table(
        "t2",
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
    .expect("create t2");
    db.insert(
        "t",
        ruscadb::ScalarMap::from([
            ("id".to_string(), ruscadb::ScalarValue::Int(1)),
            (
                "name".to_string(),
                ruscadb::ScalarValue::Text("uno".to_string()),
            ),
        ]),
    )
    .expect("insert 1");
    db.insert(
        "t",
        ruscadb::ScalarMap::from([
            ("id".to_string(), ruscadb::ScalarValue::Int(2)),
            (
                "name".to_string(),
                ruscadb::ScalarValue::Text("dos".to_string()),
            ),
        ]),
    )
    .expect("insert 2");
    db
}

async fn start(db: Database) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("addr");
    let handle = tokio::spawn(async move {
        let _ = FlightServer::new(db).serve_on(listener).await;
    });
    (address, handle)
}

async fn client(address: std::net::SocketAddr) -> FlightClient {
    let channel = tonic::transport::Channel::from_shared(format!("http://{address}"))
        .expect("channel")
        .connect()
        .await
        .expect("connect");
    FlightClient::new(channel)
}

#[tokio::test] // @spec AC-0219-01
async fn test_ac_0219_01_flight_roundtrip() {
    let dir = tempfile::tempdir().expect("dir");
    let (address, server) = start(setup(&dir.path().join("flight.db"))).await;
    let mut client = client(address).await;
    let info = client
        .get_flight_info(FlightDescriptor::new_cmd("SELECT * FROM t"))
        .await
        .expect("info");
    let schema = info.clone().try_decode_schema().expect("schema");
    assert_eq!(schema.fields().len(), 2);
    let ticket = info.endpoint[0].ticket.clone().expect("ticket");
    let batches: Vec<RecordBatch> = client
        .do_get(ticket)
        .await
        .expect("do_get")
        .try_collect()
        .await
        .expect("batches");
    assert_eq!(batches.iter().map(RecordBatch::num_rows).sum::<usize>(), 2);
    server.abort();
}

#[tokio::test] // @spec AC-0219-02
async fn test_ac_0219_02_flight_tls_fail_closed() {
    let dir = tempfile::tempdir().expect("dir");
    let db = setup(&dir.path().join("flight-tls.db"));
    let error = FlightServer::new(db)
        .serve(FlightConfig {
            bind: "127.0.0.1:0".to_string(),
            require_tls: true,
        })
        .await
        .expect_err("TLS sin adapter debe fallar");
    assert!(error.to_string().contains("fail-closed"));
}

#[tokio::test] // @spec AC-0219-03
async fn test_ac_0219_03_flight_do_put() {
    let dir = tempfile::tempdir().expect("dir");
    let (address, server) = start(setup(&dir.path().join("flight-put.db"))).await;
    let mut client = client(address).await;
    let schema = Arc::new(Schema::new(vec![
        Field::new("id", DataType::Int64, true),
        Field::new("name", DataType::Utf8, true),
    ]));
    let batch = RecordBatch::try_new(
        schema,
        vec![
            Arc::new(Int64Array::from(vec![7])),
            Arc::new(StringArray::from(vec!["siete"])),
        ],
    )
    .expect("batch");
    let stream = FlightDataEncoderBuilder::new()
        .with_flight_descriptor(Some(FlightDescriptor::new_path(vec!["t2".to_string()])))
        .build(futures::stream::iter(vec![Ok(batch)]));
    let results: Vec<arrow_flight::PutResult> = client
        .do_put(stream)
        .await
        .expect("do_put")
        .try_collect()
        .await
        .expect("put results");
    assert_eq!(results.len(), 1);

    let info = client
        .get_flight_info(FlightDescriptor::new_cmd("SELECT * FROM t2"))
        .await
        .expect("info");
    let ticket = info.endpoint[0].ticket.clone().expect("ticket");
    let batches: Vec<RecordBatch> = client
        .do_get(ticket)
        .await
        .expect("do_get")
        .try_collect()
        .await
        .expect("batches");
    assert_eq!(batches.iter().map(RecordBatch::num_rows).sum::<usize>(), 1);
    server.abort();
}

#[tokio::test] // @spec AC-0219-04
async fn test_ac_0219_04_flight_schema() {
    let dir = tempfile::tempdir().expect("dir");
    let (address, server) = start(setup(&dir.path().join("flight-schema.db"))).await;
    let mut client = client(address).await;
    let schema = client
        .get_schema(FlightDescriptor::new_cmd("SELECT * FROM t"))
        .await
        .expect("schema");
    assert_eq!(schema.fields().len(), 2);
    server.abort();
}
