//! Contrato de la matriz de features de la fachada (SPEC-0261).
//!
//! Los tests deben pasar tanto con features default como con
//! `--no-default-features`, porque validan el manifiesto, las implicaciones y
//! los fallbacks exactos cuando una feature opcional no esta activa.

#![allow(clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet};

use ruscadb::{
    ColumnDef, ColumnType, Database, DbConfig, EdgeSet, Embedding, EmbeddingMeta, Metric, Record,
    RecordId, RecordMeta, ScalarMap, ScalarValue,
};

/// Payload que obliga a cada fila a ocupar su propia pagina (4 KiB).
const PAYLOAD_BYTES: usize = 2000;

/// Lee `[features]` de `Cargo.toml` y devuelve `nombre -> valor` sin `default`.
fn declared_features() -> BTreeMap<String, String> {
    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
        .expect("Cargo.toml");
    let section = manifest
        .split_once("[features]")
        .map(|(_, rest)| rest)
        .expect("seccion [features]");
    let mut features = BTreeMap::new();
    for raw_line in section.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') {
            break;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() || name == "default" {
            continue;
        }
        features.insert(name.to_string(), value.trim().to_string());
    }
    features
}

/// Extrae los nombres de features habilitados de un valor `[...]` de Cargo.toml.
fn enabled_features(value: &str) -> BTreeSet<String> {
    value
        .split('"')
        .skip(1)
        .step_by(2)
        .map(ToOwned::to_owned)
        .collect()
}

/// Abre una base temporal con pool amplio.
fn open_test_db(tag: &str) -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().expect("directorio temporal");
    let path = dir.path().join(format!("{tag}.db"));
    let database = Database::open(DbConfig::new(&path, 128)).expect("apertura");
    (dir, database)
}

/// Crea `items(id INT, name TEXT)`.
fn create_items(database: &mut Database) {
    database
        .create_table(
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

/// Inserta una fila con embedding L2 y devuelve su `RecordId`.
fn insert_vector(database: &mut Database, id: i64, name: &str, vector: &[f32]) -> RecordId {
    let record_id = RecordId::new();
    let record = Record {
        id: record_id,
        scalars: ScalarMap::from([
            ("id".to_string(), ScalarValue::Int(id)),
            ("name".to_string(), ScalarValue::Text(name.to_string())),
        ]),
        doc: None,
        edges: EdgeSet::default(),
        vector: Some(
            Embedding::new(
                vector.to_vec(),
                EmbeddingMeta {
                    model_id: "test".to_string(),
                    dim: vector.len(),
                    metric: Metric::L2,
                },
            )
            .expect("embedding"),
        ),
        blob: None,
        meta: RecordMeta::default(),
    };
    database.insert_record("items", record).expect("insert");
    record_id
}

/// AC-0261-01: `FEATURES` iguala las claves publicas de `[features]` y las
/// features compuestas implican su feature base.
#[test] // @spec AC-0261-01
fn test_ac_0261_01_feature_manifest_and_implications() {
    let declared = declared_features();
    let manifest: BTreeSet<&str> = ruscadb::FEATURES.iter().copied().collect();
    let declared_names: BTreeSet<&str> = declared.keys().map(String::as_str).collect();
    assert_eq!(
        manifest, declared_names,
        "FEATURES debe igualar las claves publicas de [features] sin `default`"
    );
    assert_eq!(manifest.len(), 77, "la matriz vigente declara 77 features");

    let expected: &[(&str, &[&str])] = &[
        ("geo", &["rtree-split"]),
        ("spatial", &["geo"]),
        ("sync", &["crdt-sync"]),
        ("branching", &["cow-btree"]),
        ("ivf-clustering", &["ivf-pq"]),
        ("otel-real", &["otel"]),
        ("prepared", &["prepared-real"]),
        ("zstd-real", &["zstd-compression"]),
        ("pgwire-real", &["pgwire"]),
        ("pgwire-tcp", &["pgwire"]),
        ("pgwire-tls", &["pgwire-tcp", "metrics-http-tls"]),
        ("otel-http", &["otel-real"]),
        ("metrics-http", &["observability"]),
        ("metrics-http-tls", &["metrics-http"]),
        ("arrow-flight", &["arrow-columnar"]),
    ];
    for (feature, required) in expected {
        let value = declared
            .get(*feature)
            .unwrap_or_else(|| panic!("feature '{feature}' ausente en Cargo.toml"));
        let enabled = enabled_features(value);
        for dependency in *required {
            assert!(
                enabled.contains(*dependency),
                "feature '{feature}' debe implicar '{dependency}': {value}"
            );
        }
    }
}

/// AC-0261-02: con o sin `rabitq`/`acorn`, los KNN conservan orden exacto y
/// respetan el conjunto `allowed`.
#[test] // @spec AC-0261-02
fn test_ac_0261_02_knn_fallbacks_preserve_contract() {
    let (_dir, mut database) = open_test_db("feature_matrix_knn");
    create_items(&mut database);
    let origen = insert_vector(&mut database, 1, "origen", &[0.0, 0.0, 0.0]);
    let cerca = insert_vector(&mut database, 2, "cerca", &[0.1, 0.1, 0.1]);
    let _medio = insert_vector(&mut database, 3, "medio", &[3.0, 3.0, 3.0]);
    let lejos = insert_vector(&mut database, 4, "lejos", &[9.0, 9.0, 9.0]);
    let query = [0.0f32, 0.0, 0.0];

    let quantized = database
        .search_vectors_quantized("items", &query, 2)
        .expect("quantized");
    assert_eq!(
        quantized.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![origen, cerca],
        "QUANTIZED debe conservar el orden exacto por distancia"
    );
    assert!(
        quantized[0].1 <= quantized[1].1,
        "distancias ordenadas: {quantized:?}"
    );

    let bq = database
        .search_vectors_bq("items", &query, 2, 4)
        .expect("bq");
    assert_eq!(
        bq.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![origen, cerca],
        "search_vectors_bq debe coincidir con el oraculo exacto"
    );

    let allowed = BTreeSet::from([lejos]);
    let filtered = database
        .search_vectors_filtered("items", &query, 2, &allowed)
        .expect("filtered");
    assert_eq!(
        filtered.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![lejos],
        "FILTERED solo devuelve los ids admitidos"
    );
}

/// AC-0261-03: con o sin `mvcc-gc-real`/`page-checksums`, `reap` purga la fila
/// obsoleta y `page_fingerprint` es estable.
#[test] // @spec AC-0261-03
fn test_ac_0261_03_reap_and_fingerprint_fallbacks() {
    let (_dir, mut database) = open_test_db("feature_matrix_fallback");
    database
        .create_table(
            "t",
            vec![
                ColumnDef {
                    name: "a".to_string(),
                    col_type: ColumnType::Int,
                },
                ColumnDef {
                    name: "payload".to_string(),
                    col_type: ColumnType::Text,
                },
            ],
        )
        .expect("create_table");
    let payload = "x".repeat(PAYLOAD_BYTES);
    let mut ids = Vec::new();
    for value in 0..3 {
        let scalars = ScalarMap::from([
            ("a".to_string(), ScalarValue::Int(value)),
            ("payload".to_string(), ScalarValue::Text(payload.clone())),
        ]);
        ids.push(database.insert("t", scalars).expect("insert"));
    }
    let before = database.page_fingerprint().expect("fingerprint");
    assert!(before.0 > 0, "debe leer paginas: {before:?}");
    assert_eq!(
        before,
        database.page_fingerprint().expect("fingerprint estable"),
        "page_fingerprint debe ser estable"
    );

    assert!(database.delete("t", &ids[1]).expect("delete"));
    let reclaimed = database.reap().expect("reap");
    assert_eq!(
        reclaimed, 1,
        "la fila borrada ocupa su propia pagina y debe purgarse"
    );
    let rows = database.execute("SELECT * FROM t").expect("select");
    assert_eq!(rows.len(), 2, "solo quedan las filas vivas");

    let after = database.page_fingerprint().expect("fingerprint tras reap");
    assert!(after.0 > 0);
    assert_eq!(
        after,
        database
            .page_fingerprint()
            .expect("fingerprint estable tras reap")
    );
}
