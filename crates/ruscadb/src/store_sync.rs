//! Replicación de estado del store por deltas CRDT (SPEC-0259).
//!
//! Exporta deltas de filas por tabla/clave desde un checkpoint y los aplica con
//! resolución LWW determinista `(counter, actor)`, reloj vectorial y tombstones.
//! El estado de versiones vive en un sidecar `<data>.sync.json`; las filas se
//! leen/escriben con la API de `Database` (sin cambiar el formato del WAL).

#![allow(clippy::type_complexity)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use ruscadb_core::{RuscaError, ScalarMap, ScalarValue};
use serde::{Deserialize, Serialize};

use crate::catalog::ColumnType;
use crate::database::Database;

/// Versión lógica de una entrada: `(counter, actor)` + reloj vectorial.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncVersion {
    /// Contador monótono de la escritura.
    pub counter: u64,
    /// Actor que realizó la escritura.
    pub actor: String,
    /// Reloj vectorial observado.
    pub clock: BTreeMap<String, u64>,
}

/// Entrada del delta: `put` (`value = Some`) o tombstone (`None`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncEntry {
    /// Tabla destino.
    pub table: String,
    /// Columna usada como clave estable.
    pub key_column: String,
    /// Valor de la clave serializado.
    pub key: String,
    /// Fila completa (`None` = borrado).
    pub value: Option<ScalarMap>,
    /// Versión LWW de la entrada.
    pub version: SyncVersion,
}

/// Delta exportable entre instancias.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncDelta {
    /// Actor que exportó el delta.
    pub actor: String,
    /// Checkpoint máximo observado al exportar.
    pub checkpoint: u64,
    /// Entradas ordenadas por versión.
    pub entries: Vec<SyncEntry>,
}

/// Resultado de aplicar un delta en una instancia.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Entradas aplicadas que ganaron LWW.
    pub applied: usize,
    /// Entradas ignoradas por ser antiguas o duplicadas.
    pub skipped: usize,
    /// Conflictos detectados con otra versión concurrente.
    pub conflicts: usize,
    /// Reloj vectorial resultante (nunca retrocede).
    pub vector_clock: BTreeMap<String, u64>,
}

#[derive(Debug, Clone)]
struct StoredRow {
    version: SyncVersion,
    fingerprint: String,
}

#[derive(Debug, Default)]
struct SyncState {
    actor: String,
    seq: u64,
    clock: BTreeMap<String, u64>,
    rows: BTreeMap<(String, String), StoredRow>,
    tombstones: BTreeMap<(String, String), SyncVersion>,
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn state_path(database: &Database) -> PathBuf {
    database.sidecar_path("sync.json")
}

fn actor_for(database: &Database) -> String {
    let key = database.audit_path().to_string_lossy();
    format!("r{:016x}", fnv1a(key.as_bytes()))
}

fn parse_version(value: &serde_json::Value) -> Option<SyncVersion> {
    let counter = value.get("counter")?.as_u64()?;
    let actor = value.get("actor")?.as_str()?.to_string();
    let mut clock = BTreeMap::new();
    if let Some(map) = value.get("clock").and_then(serde_json::Value::as_object) {
        for (key, item) in map {
            if let Some(counter) = item.as_u64() {
                clock.insert(key.clone(), counter);
            }
        }
    }
    Some(SyncVersion {
        counter,
        actor,
        clock,
    })
}

fn version_json(version: &SyncVersion) -> serde_json::Value {
    let clock: serde_json::Map<String, serde_json::Value> = version
        .clock
        .iter()
        .map(|(actor, counter)| (actor.clone(), serde_json::json!(counter)))
        .collect();
    serde_json::json!({
        "counter": version.counter,
        "actor": version.actor,
        "clock": clock,
    })
}

fn load_state(database: &Database) -> Result<SyncState, RuscaError> {
    let path = state_path(database);
    let mut state = SyncState {
        actor: actor_for(database),
        ..SyncState::default()
    };
    if !path.exists() {
        return Ok(state);
    }
    let text = fs::read_to_string(&path)?;
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| RuscaError::InvalidConfig(format!("sync state JSON: {e}")))?;
    if let Some(actor) = value.get("actor").and_then(serde_json::Value::as_str) {
        state.actor = actor.to_string();
    }
    state.seq = value
        .get("seq")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    if let Some(clock) = value.get("clock").and_then(serde_json::Value::as_object) {
        for (actor, counter) in clock {
            if let Some(counter) = counter.as_u64() {
                state.clock.insert(actor.clone(), counter);
            }
        }
    }
    for entry in value
        .get("rows")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        let (Some(table), Some(key), Some(fingerprint)) = (
            entry.get("table").and_then(serde_json::Value::as_str),
            entry.get("key").and_then(serde_json::Value::as_str),
            entry.get("fingerprint").and_then(serde_json::Value::as_str),
        ) else {
            continue;
        };
        let Some(version) = parse_version(entry) else {
            continue;
        };
        state.rows.insert(
            (table.to_string(), key.to_string()),
            StoredRow {
                version,
                fingerprint: fingerprint.to_string(),
            },
        );
    }
    for entry in value
        .get("tombstones")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        let (Some(table), Some(key)) = (
            entry.get("table").and_then(serde_json::Value::as_str),
            entry.get("key").and_then(serde_json::Value::as_str),
        ) else {
            continue;
        };
        if let Some(version) = parse_version(entry) {
            state
                .tombstones
                .insert((table.to_string(), key.to_string()), version);
        }
    }
    Ok(state)
}

fn save_state(database: &Database, state: &SyncState) -> Result<(), RuscaError> {
    let rows: Vec<serde_json::Value> = state
        .rows
        .iter()
        .map(|((table, key), stored)| {
            let mut value = version_json(&stored.version);
            value["table"] = serde_json::json!(table);
            value["key"] = serde_json::json!(key);
            value["fingerprint"] = serde_json::json!(stored.fingerprint);
            value
        })
        .collect();
    let tombstones: Vec<serde_json::Value> = state
        .tombstones
        .iter()
        .map(|((table, key), version)| {
            let mut value = version_json(version);
            value["table"] = serde_json::json!(table);
            value["key"] = serde_json::json!(key);
            value
        })
        .collect();
    let value = serde_json::json!({
        "actor": state.actor,
        "seq": state.seq,
        "clock": state.clock,
        "rows": rows,
        "tombstones": tombstones,
    });
    let path = state_path(database);
    let tmp = path.with_extension("sync.json.tmp");
    fs::write(
        &tmp,
        serde_json::to_vec_pretty(&value)
            .map_err(|e| RuscaError::InvalidConfig(format!("sync state serialize: {e}")))?,
    )?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

fn next_version(state: &mut SyncState) -> SyncVersion {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let counter = now.max(state.seq.saturating_add(1));
    state.seq = counter;
    let entry = state.clock.entry(state.actor.clone()).or_insert(0);
    *entry += 1;
    SyncVersion {
        counter,
        actor: state.actor.clone(),
        clock: state.clock.clone(),
    }
}

fn version_wins(candidate: &SyncVersion, current: &SyncVersion) -> bool {
    if candidate.counter != current.counter {
        candidate.counter > current.counter
    } else {
        candidate.actor > current.actor
    }
}

fn scalar_key(value: &ScalarValue) -> String {
    match value {
        ScalarValue::Null => "null".to_string(),
        ScalarValue::Bool(inner) => inner.to_string(),
        ScalarValue::Int(inner) => inner.to_string(),
        ScalarValue::UInt(inner) => inner.to_string(),
        ScalarValue::Float(inner) => inner.to_string(),
        ScalarValue::Text(inner) => inner.clone(),
        ScalarValue::Bytes(inner) => hex::encode(inner),
        ScalarValue::TimestampMillis(inner) => inner.to_string(),
    }
}

fn sql_literal(column_type: ColumnType, key: &str) -> String {
    match column_type {
        ColumnType::Int => key
            .parse::<i64>()
            .map(|value| value.to_string())
            .unwrap_or_else(|_| format!("'{}'", key.replace('\'', "''"))),
        ColumnType::Float => key
            .parse::<f64>()
            .map(|value| value.to_string())
            .unwrap_or_else(|_| format!("'{}'", key.replace('\'', "''"))),
        ColumnType::Bool => {
            if key.eq_ignore_ascii_case("true") || key == "1" {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
        ColumnType::Text => format!("'{}'", key.replace('\'', "''")),
    }
}

impl Database {
    /// Exporta un delta de filas del store desde `since_checkpoint`.
    ///
    /// La identidad de fila es la primera columna del esquema de cada tabla.
    /// Sólo se emiten entradas con `version.counter > since_checkpoint`.
    ///
    /// Args:
    ///     since_checkpoint: Checkpoint del consumidor (0 = estado completo).
    ///
    /// Returns:
    ///     [`SyncDelta`] ordenado y determinista.
    ///
    /// Errors:
    ///     Los de catálogo/consulta de `Database` o el sidecar de sync.
    pub fn export_sync_delta(&mut self, since_checkpoint: u64) -> Result<SyncDelta, RuscaError> {
        let mut state = load_state(self)?;
        let mut tables = self.tables()?;
        tables.sort();
        let catalog = self.catalog()?;
        let mut current: BTreeMap<(String, String), (String, ScalarMap, String)> = BTreeMap::new();
        for table in tables {
            let definition = catalog.get(&table)?.clone();
            let Some(key_column) = definition.columns.first().map(|column| column.name.clone())
            else {
                continue;
            };
            let rows = self.execute(&format!("SELECT * FROM {table}"))?;
            for row in rows {
                let Some(key_scalar) = row.get(&key_column) else {
                    continue;
                };
                let key = scalar_key(key_scalar);
                let fingerprint = format!("{row:?}");
                current.insert((table.clone(), key), (key_column.clone(), row, fingerprint));
            }
        }
        let mut entries: Vec<SyncEntry> = Vec::new();
        let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
        for (key, (key_column, row, fingerprint)) in &current {
            seen.insert(key.clone());
            let version = match state.rows.get(key) {
                Some(stored) if stored.fingerprint == *fingerprint => stored.version.clone(),
                _ => {
                    state.tombstones.remove(key);
                    next_version(&mut state)
                }
            };
            state.rows.insert(
                key.clone(),
                StoredRow {
                    version: version.clone(),
                    fingerprint: fingerprint.clone(),
                },
            );
            if version.counter > since_checkpoint {
                entries.push(SyncEntry {
                    table: key.0.clone(),
                    key_column: key_column.clone(),
                    key: key.1.clone(),
                    value: Some(row.clone()),
                    version,
                });
            }
        }
        let stale: Vec<(String, String)> = state
            .rows
            .keys()
            .filter(|key| !seen.contains(*key))
            .cloned()
            .collect();
        for key in stale {
            state.rows.remove(&key);
            let version = next_version(&mut state);
            state.tombstones.insert(key.clone(), version.clone());
            if version.counter > since_checkpoint {
                entries.push(SyncEntry {
                    table: key.0.clone(),
                    key_column: catalog
                        .get(&key.0)
                        .ok()
                        .and_then(|def| def.columns.first().map(|c| c.name.clone()))
                        .unwrap_or_else(|| "id".to_string()),
                    key: key.1.clone(),
                    value: None,
                    version,
                });
            }
        }
        for (key, version) in &state.tombstones {
            if version.counter > since_checkpoint
                && !entries.iter().any(|entry| {
                    entry.table == key.0 && entry.key == key.1 && entry.value.is_none()
                })
            {
                entries.push(SyncEntry {
                    table: key.0.clone(),
                    key_column: catalog
                        .get(&key.0)
                        .ok()
                        .and_then(|def| def.columns.first().map(|c| c.name.clone()))
                        .unwrap_or_else(|| "id".to_string()),
                    key: key.1.clone(),
                    value: None,
                    version: version.clone(),
                });
            }
        }
        entries.sort_by(|left, right| {
            (left.version.counter, &left.table, &left.key).cmp(&(
                right.version.counter,
                &right.table,
                &right.key,
            ))
        });
        save_state(self, &state)?;
        Ok(SyncDelta {
            actor: state.actor.clone(),
            checkpoint: state.seq,
            entries,
        })
    }

    /// Aplica un delta remoto con resolución LWW e idempotencia por versión.
    ///
    /// Valida todas las entradas antes de mutar (un delta inválido no deja
    /// filas parciales). Un conflicto se resuelve por `(counter, actor)`
    /// mayor; la entrada perdedora se cuenta en `conflicts` y `skipped`.
    ///
    /// Args:
    ///     delta: Delta exportado por otra instancia.
    ///
    /// Returns:
    ///     [`SyncReport`] con aplicadas, omitidas, conflictos y reloj vectorial.
    ///
    /// Errors:
    ///     `TableNotFound`/`ColumnNotFound`/`TypeMismatch` si el delta no encaja.
    pub fn apply_sync_delta(&mut self, delta: &SyncDelta) -> Result<SyncReport, RuscaError> {
        let catalog = self.catalog()?;
        for entry in &delta.entries {
            let definition = catalog.get(&entry.table)?;
            if !definition
                .columns
                .iter()
                .any(|column| column.name == entry.key_column)
            {
                return Err(RuscaError::ColumnNotFound {
                    column: entry.key_column.clone(),
                });
            }
            if let Some(value) = &entry.value {
                crate::table_api::validate_scalars(definition, &entry.table, value.clone())?;
            }
        }
        let had_tx = self.active_tx.is_some();
        if !had_tx {
            self.begin();
        }
        let mut state = load_state(self)?;
        let mut report = SyncReport::default();
        let outcome: Result<(), RuscaError> = (|| {
            for entry in &delta.entries {
                let key = (entry.table.clone(), entry.key.clone());
                let existing = state
                    .rows
                    .get(&key)
                    .map(|stored| stored.version.clone())
                    .or_else(|| state.tombstones.get(&key).cloned());
                for (actor, counter) in &entry.version.clock {
                    let target = state.clock.entry(actor.clone()).or_insert(0);
                    if *counter > *target {
                        *target = *counter;
                    }
                }
                if let Some(existing) = &existing {
                    let different = existing.counter != entry.version.counter
                        || existing.actor != entry.version.actor;
                    if different {
                        report.conflicts += 1;
                    }
                    if !version_wins(&entry.version, existing) {
                        report.skipped += 1;
                        continue;
                    }
                }
                let definition = catalog.get(&entry.table)?;
                let column_type = definition
                    .columns
                    .iter()
                    .find(|column| column.name == entry.key_column)
                    .map(|column| column.col_type)
                    .unwrap_or(ColumnType::Text);
                let literal = sql_literal(column_type, &entry.key);
                match &entry.value {
                    Some(value) => {
                        let table = &entry.table;
                        let key_column = &entry.key_column;
                        let existing_rows = self.execute(&format!(
                            "SELECT * FROM {table} WHERE {key_column} = {literal}"
                        ))?;
                        if !existing_rows.is_empty() {
                            self.execute(&format!(
                                "DELETE FROM {table} WHERE {key_column} = {literal}"
                            ))?;
                        }
                        self.insert(table, value.clone())?;
                        let fingerprint = format!("{value:?}");
                        state.rows.insert(
                            key.clone(),
                            StoredRow {
                                version: entry.version.clone(),
                                fingerprint,
                            },
                        );
                        state.tombstones.remove(&key);
                    }
                    None => {
                        let table = &entry.table;
                        let key_column = &entry.key_column;
                        let _ = self.execute(&format!(
                            "DELETE FROM {table} WHERE {key_column} = {literal}"
                        ))?;
                        state.rows.remove(&key);
                        state.tombstones.insert(key.clone(), entry.version.clone());
                    }
                }
                state.seq = state.seq.max(entry.version.counter);
                report.applied += 1;
            }
            Ok(())
        })();
        if let Err(error) = outcome {
            if !had_tx {
                let _ = self.rollback();
            }
            return Err(error);
        }
        if !had_tx {
            self.commit()?;
        }
        state.seq = state.seq.max(delta.checkpoint);
        save_state(self, &state)?;
        report.vector_clock = state.clock;
        Ok(report)
    }
}
