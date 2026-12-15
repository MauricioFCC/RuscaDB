//! Vertical RAG de ejemplo (SPEC-0248).

use ruscadb::{Database, DbConfig};

fn main() {
    let path = std::env::temp_dir().join("ruscadb_vertical_rag.db");
    match Database::open(DbConfig::new(&path, 16)) {
        Ok(db) => {
            let _ = db.is_read_only();
            if let Err(error) = db.close() {
                eprintln!("vertical-rag close: {error}");
            }
        }
        Err(error) => eprintln!("vertical-rag: {error}"),
    }
}
