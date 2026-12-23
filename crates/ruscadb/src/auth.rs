//! RBAC por rol de instancia + audit en memoria (SPEC-0066).
//!
//! Rol por defecto `Admin` (cero regresión). `Read` no escribe; `Write` no
//! administra; `Admin` lo puede todo. El audit (OFF por defecto) captura
//! operaciones (`insert*`, `execute`, `put_blob`, administración) en memoria,
//! en orden y con timestamp en nanos.

use std::path::Path;

use ruscadb_core::RuscaError;
use sha2::{Digest, Sha256};

use crate::database::Database;

/// Hash genesis de la cadena de audit (64 ceros hex).
pub(crate) const AUDIT_CHAIN_GENESIS: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

/// Tope del fichero de audit antes de rotar (SPEC-0073).
pub(crate) const MAX_AUDIT_BYTES: u64 = 1_048_576;
/// Máximo de entradas cargadas en memoria al abrir (SPEC-0073).
pub(crate) const MAX_AUDIT_ENTRIES: usize = 10_000;

/// Rol de instancia de la base (SPEC-0066).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Solo lectura: puede consultar, no escribir ni administrar.
    Read,
    /// Lectura + escritura de datos; no administrar.
    Write,
    /// Todo: lectura, escritura y administración.
    Admin,
}

impl Default for Role {
    /// Una base nueva se abre como `Admin` (cero regresión).
    fn default() -> Self {
        Self::Admin
    }
}

/// Entrada del registro de auditoría en memoria (SPEC-0066).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    /// Operación auditada (p. ej. `insert`, `execute`, `put_blob`).
    pub action: String,
    /// Detalle libre (query o payload truncado).
    pub detail: String,
    /// Timestamp en nanos desde la época (monótono de reloj).
    pub nanos: u64,
}

/// Resultado de verificar la cadena de hashes del audit persistido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditVerification {
    /// `true` si todas las entradas son validas y encadenan correctamente.
    pub valid: bool,
    /// Numero de entradas validas antes de la primera invalida (o total).
    pub entries: usize,
    /// Numero de linea (1-based) de la primera entrada invalida, si existe.
    pub first_invalid: Option<usize>,
    /// Motivo accionable de la primera entrada invalida.
    pub reason: Option<String>,
}

/// Hash de cadena para una entrada de audit (`prev_hash || payload`).
///
/// Args:
///     prev_hash: Hash de la entrada anterior (genesis para la primera).
///     action: Operacion auditada.
///     detail: Detalle libre.
///     nanos: Timestamp monotono.
///
/// Returns:
///     SHA-256 hexadecimal de `prev_hash\nAction\nDetail\nnanos`.
fn audit_chain_hash(prev_hash: &str, action: &str, detail: &str, nanos: u64) -> String {
    let mut hasher = Sha256::new();
    hasher.update(prev_hash.as_bytes());
    hasher.update(b"\n");
    hasher.update(action.as_bytes());
    hasher.update(b"\n");
    hasher.update(detail.as_bytes());
    hasher.update(b"\n");
    hasher.update(nanos.to_string().as_bytes());
    hex::encode(hasher.finalize())
}

/// Verifica la integridad y cadena de hashes de un fichero de audit JSONL.
///
/// Cada linea debe ser `payload_json\t<crc32c>`; las entradas con cadena
/// incluyen `prev_hash` y `hash`. Las lineas legacy (sin cadena) se aceptan si
/// su CRC es valido. Detecta alteracion, borrado y reordenacion de entradas.
///
/// Args:
///     path: Ruta del fichero `<data>.audit.jsonl`.
///
/// Returns:
///     [`AuditVerification`] con `valid`, entradas validas, primera linea
///     invalida (1-based) y motivo.
///
/// Errors:
///     [`RuscaError::Io`] si el fichero existe pero no se puede leer.
pub fn verify_audit_chain(path: &Path) -> Result<AuditVerification, RuscaError> {
    if !path.exists() {
        return Ok(AuditVerification {
            valid: true,
            entries: 0,
            first_invalid: None,
            reason: None,
        });
    }
    let content = std::fs::read_to_string(path)?;
    let mut current_hash = AUDIT_CHAIN_GENESIS.to_string();
    let mut entries = 0usize;
    for (index, line) in content.lines().enumerate() {
        let line_number = index + 1;
        if line.trim().is_empty() {
            continue;
        }
        let invalid = |reason: String| AuditVerification {
            valid: false,
            entries,
            first_invalid: Some(line_number),
            reason: Some(reason),
        };
        let Some((payload_text, crc_text)) = line.split_once('\t') else {
            return Ok(invalid("linea sin CRC32C".to_string()));
        };
        let Ok(expected_crc) = crc_text.trim().parse::<u32>() else {
            return Ok(invalid("CRC32C no numerico".to_string()));
        };
        if crc32c::crc32c(payload_text.as_bytes()) != expected_crc {
            return Ok(invalid("CRC32C no coincide".to_string()));
        }
        let Ok(payload) = serde_json::from_str::<serde_json::Value>(payload_text) else {
            return Ok(invalid("payload JSON invalido".to_string()));
        };
        let (Some(action), Some(detail), Some(nanos)) = (
            payload.get("action").and_then(serde_json::Value::as_str),
            payload.get("detail").and_then(serde_json::Value::as_str),
            payload.get("nanos").and_then(serde_json::Value::as_u64),
        ) else {
            return Ok(invalid("payload sin action/detail/nanos".to_string()));
        };
        let prev_hash = payload.get("prev_hash").and_then(serde_json::Value::as_str);
        let stored_hash = payload.get("hash").and_then(serde_json::Value::as_str);
        match (prev_hash, stored_hash) {
            (Some(prev_hash), Some(stored_hash)) => {
                if prev_hash != current_hash {
                    return Ok(invalid(format!(
                        "prev_hash no coincide con la entrada anterior (se esperaba {current_hash})"
                    )));
                }
                let computed = audit_chain_hash(prev_hash, action, detail, nanos);
                if computed != stored_hash {
                    return Ok(invalid(
                        "hash de cadena no coincide (payload alterado)".to_string(),
                    ));
                }
                current_hash = stored_hash.to_string();
            }
            (None, None) => {}
            _ => {
                return Ok(invalid("entrada con cadena de hash incompleta".to_string()));
            }
        }
        entries += 1;
    }
    Ok(AuditVerification {
        valid: true,
        entries,
        first_invalid: None,
        reason: None,
    })
}

impl Database {
    /// Cambia el rol de la instancia (solo `Admin`).
    ///
    /// Args:
    ///     role: Nuevo rol.
    ///
    /// Errors:
    ///     [`RuscaError::PermissionDenied`] si el rol actual no es `Admin`.
    pub fn set_role(&mut self, role: Role) -> Result<(), RuscaError> {
        self.require_admin("set_role")?;
        self.role = role;
        Ok(())
    }

    /// Rol vigente de la instancia.
    ///
    /// Returns:
    ///     El rol configurado (por defecto `Admin`).
    pub fn current_role(&self) -> Role {
        self.role
    }

    /// Habilita o deshabilita la captura de auditoría (solo `Admin`).
    ///
    /// Args:
    ///     enabled: `true` empieza a capturar operaciones.
    ///
    /// Errors:
    ///     [`RuscaError::PermissionDenied`] si el rol actual no es `Admin`.
    pub fn set_audit(&mut self, enabled: bool) -> Result<(), RuscaError> {
        self.require_admin("set_audit")?;
        self.audit_enabled = enabled;
        Ok(())
    }

    /// Devuelve el trail de auditoría acumulado.
    ///
    /// Returns:
    ///     Las entradas en orden de captura (append-only).
    pub fn audit_trail(&self) -> Vec<AuditEntry> {
        self.audit.clone()
    }

    /// Vacía el trail SIN deshabilitar la captura (solo `Admin`).
    ///
    /// Errors:
    ///     [`RuscaError::PermissionDenied`] si el rol actual no es `Admin`.
    pub fn clear_audit(&mut self) -> Result<(), RuscaError> {
        self.require_admin("clear_audit")?;
        self.audit.clear();
        self.audit_chain_hash.clear();
        // Coherencia con la persistencia (SPEC-0073): el fichero también se vacía.
        let path = self.audit_path().to_path_buf();
        if path.exists() {
            std::fs::write(&path, b"")?;
        }
        Ok(())
    }

    /// Ruta del fichero de audit persistido (SPEC-0073).
    ///
    /// Returns:
    ///     La ruta `<data>.audit.jsonl` vigente.
    pub(crate) fn audit_path(&self) -> &std::path::Path {
        &self.audit_path
    }

    /// Ruta del sidecar `<data>.<name>` derivada del `data_path` de la base.
    ///
    /// Args:
    ///     name: Nombre del sidecar (p. ej. `ts_ohlcv.json`).
    ///
    /// Returns:
    ///     Ruta `<data>.<name>` en el mismo directorio que el audit.
    pub(crate) fn sidecar_path(&self, name: &str) -> std::path::PathBuf {
        let audit = self.audit_path();
        let base = audit
            .file_name()
            .and_then(|value| value.to_str())
            .and_then(|value| value.strip_suffix(".audit.jsonl"))
            .unwrap_or("ruscadb");
        audit.with_file_name(format!("{base}.{name}"))
    }

    /// Requiere rol `Write` o superior para operaciones de escritura.
    ///
    /// Args:
    ///     action: Operación que se autoriza.
    ///
    /// Errors:
    ///     [`RuscaError::PermissionDenied`] con la acción si el rol es `Read`.
    pub(crate) fn require_write(&mut self, action: &str) -> Result<(), RuscaError> {
        match self.role {
            Role::Read => {
                self.note_audit("denied", action);
                Err(RuscaError::PermissionDenied {
                    action: action.to_string(),
                })
            }
            Role::Write | Role::Admin => Ok(()),
        }
    }

    /// Requiere rol `Admin` para operaciones de administración.
    ///
    /// Args:
    ///     action: Operación que se autoriza.
    ///
    /// Errors:
    ///     [`RuscaError::PermissionDenied`] con la acción si el rol no es `Admin`.
    pub(crate) fn require_admin(&mut self, action: &str) -> Result<(), RuscaError> {
        if self.role == Role::Admin {
            Ok(())
        } else {
            self.note_audit("denied", action);
            Err(RuscaError::PermissionDenied {
                action: action.to_string(),
            })
        }
    }

    /// Registra una operación en el trail si el audit está habilitado.
    ///
    /// Args:
    ///     action: Operación ejecutada.
    ///     detail: Detalle de la operación.
    pub(crate) fn note_audit(&mut self, action: &str, detail: &str) {
        if !self.audit_enabled {
            return;
        }
        // Reloj monótono (SPEC-0070): base `Instant` + contador estrictamente
        // creciente (SystemTime puede retroceder con ajustes de NTP).
        let elapsed = self.audit_epoch.elapsed().as_nanos() as u64;
        let nanos = if elapsed > self.audit_last_nanos {
            elapsed
        } else {
            self.audit_last_nanos + 1
        };
        self.audit_last_nanos = nanos;
        self.audit.push(AuditEntry {
            action: action.to_string(),
            detail: detail.to_string(),
            nanos,
        });
        // Persistencia append-only (SPEC-0073): mejor esfuerzo, el trail en
        // memoria sigue siendo la fuente inmediata.
        if let Err(error) = self.append_audit_line(action, detail, nanos) {
            self.audit_push_error(&error);
        }
    }

    /// Añade una línea al fichero de audit (con rotación por tamaño).
    ///
    /// Formato: `{"action":..,"detail":..,"nanos":N,"prev_hash":..,"hash":..}\t<crc32c>\n`.
    ///
    /// Args:
    ///     action: Operación auditada.
    ///     detail: Detalle libre.
    ///     nanos: Timestamp monótono.
    ///
    /// Errors:
    ///     [`RuscaError::Io`] si falla la escritura o la rotación.
    fn append_audit_line(
        &mut self,
        action: &str,
        detail: &str,
        nanos: u64,
    ) -> Result<(), RuscaError> {
        use std::io::Write;
        let path = self.audit_path().to_path_buf();
        if path.metadata().map(|meta| meta.len()).unwrap_or(0) > MAX_AUDIT_BYTES {
            let rotated = std::path::PathBuf::from(format!("{}.1", path.display()));
            std::fs::rename(&path, rotated)?;
            // La rotacion inicia un fichero nuevo con cadena genesis.
            self.audit_chain_hash.clear();
        }
        let prev_hash = if self.audit_chain_hash.is_empty() {
            AUDIT_CHAIN_GENESIS.to_string()
        } else {
            self.audit_chain_hash.clone()
        };
        let hash = audit_chain_hash(&prev_hash, action, detail, nanos);
        let payload = serde_json::json!({
            "action": action,
            "detail": detail,
            "nanos": nanos,
            "prev_hash": prev_hash,
            "hash": hash,
        });
        let payload_text = payload.to_string();
        let crc = crc32c::crc32c(payload_text.as_bytes());
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        file.write_all(format!("{payload_text}\t{crc}\n").as_bytes())?;
        file.flush()?;
        self.audit_chain_hash = hash;
        Ok(())
    }

    /// Carga el audit persistido al abrir la base (descarta líneas corruptas).
    ///
    /// Args:
    ///     self: Base recién abierta.
    ///
    /// Errors:
    ///     [`RuscaError::Io`] si el fichero existe pero no se puede leer.
    pub(crate) fn restore_audit(&mut self) -> Result<(), RuscaError> {
        let path = self.audit_path().to_path_buf();
        if !path.exists() {
            return Ok(());
        }
        let content = std::fs::read_to_string(&path)?;
        for line in content.lines().take(MAX_AUDIT_ENTRIES) {
            let Some((payload_text, crc_text)) = line.split_once('\t') else {
                continue; // Línea sin CRC: corrupta, se descarta.
            };
            let Ok(expected) = crc_text.trim().parse::<u32>() else {
                continue;
            };
            if crc32c::crc32c(payload_text.as_bytes()) != expected {
                continue; // CRC alterado: línea corrupta.
            }
            let Ok(payload) = serde_json::from_str::<serde_json::Value>(payload_text) else {
                continue;
            };
            let (Some(action), Some(detail), Some(nanos)) = (
                payload.get("action").and_then(serde_json::Value::as_str),
                payload.get("detail").and_then(serde_json::Value::as_str),
                payload.get("nanos").and_then(serde_json::Value::as_u64),
            ) else {
                continue;
            };
            self.audit.push(AuditEntry {
                action: action.to_string(),
                detail: detail.to_string(),
                nanos,
            });
            if let Some(hash) = payload.get("hash").and_then(serde_json::Value::as_str)
                && payload
                    .get("prev_hash")
                    .and_then(serde_json::Value::as_str)
                    .is_some()
            {
                self.audit_chain_hash = hash.to_string();
            }
            self.audit_last_nanos = self.audit_last_nanos.max(nanos);
        }
        Ok(())
    }

    /// Registra un fallo de persistencia del audit en el trail (observable).
    ///
    /// Args:
    ///     error: Error de escritura del fichero.
    fn audit_push_error(&mut self, error: &RuscaError) {
        let nanos = self.audit_last_nanos + 1;
        self.audit_last_nanos = nanos;
        self.audit.push(AuditEntry {
            action: "audit_persist_error".to_string(),
            detail: error.to_string(),
            nanos,
        });
    }

    /// Comprueba si una sentencia RQL es DML de escritura por su verbo.
    ///
    /// Args:
    ///     query: Texto RQL.
    ///
    /// Returns:
    ///     `true` si empieza por `INSERT`/`UPDATE`/`DELETE`.
    pub(crate) fn is_write_statement(query: &str) -> bool {
        let trimmed = query.trim_start();
        trimmed
            .get(..7)
            .is_some_and(|prefix| prefix.to_ascii_uppercase().starts_with("INSERT"))
            || trimmed
                .get(..6)
                .is_some_and(|prefix| prefix.to_ascii_uppercase().starts_with("UPDATE"))
            || trimmed
                .get(..6)
                .is_some_and(|prefix| prefix.to_ascii_uppercase().starts_with("DELETE"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{ColumnDef, ColumnType};
    use crate::database::DbConfig;
    use ruscadb_core::{ScalarMap, ScalarValue};

    fn open_auth_db(tag: &str) -> (tempfile::TempDir, std::path::PathBuf, Database) {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join(format!("{tag}.db"));
        let mut db = Database::open(DbConfig::new(&path, 64)).expect("open");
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
        (dir, path, db)
    }

    fn auth_row(id: i64, name: &str) -> ScalarMap {
        ScalarMap::from([
            ("id".to_string(), ScalarValue::Int(id)),
            ("name".to_string(), ScalarValue::Text(name.to_string())),
        ])
    }

    /// AC-0258-01: la cadena de hashes detecta alteracion, borrado y reordenacion
    /// e informa de la primera linea invalida (1-based).
    #[test]
    // @spec AC-0258-01
    fn test_ac_0258_01_audit_chain_detects_tampering() {
        let (_dir, path, mut db) = open_auth_db("auth_chain");
        let audit_file = path.with_extension("audit.jsonl");
        db.set_audit(true).expect("set_audit");
        for index in 1..=4 {
            db.insert("items", auth_row(index, &format!("fila-{index}")))
                .expect("insert");
        }
        db.close().expect("close");
        let valid = verify_audit_chain(&audit_file).expect("verify");
        assert!(valid.valid, "cadena valida: {valid:?}");
        assert_eq!(valid.entries, 4);
        assert_eq!(valid.first_invalid, None);
        let content = std::fs::read_to_string(&audit_file).expect("leer audit");
        let lines: Vec<String> = content.lines().map(str::to_string).collect();
        assert!(lines.len() >= 4);

        // Alteracion del payload conservando un CRC valido: el hash de cadena la detecta.
        let (payload, _) = lines[0].split_once('\t').expect("tab");
        let mut value: serde_json::Value = serde_json::from_str(payload).expect("json");
        value["detail"] = serde_json::json!("alterado");
        let tampered_payload = value.to_string();
        let tampered = format!(
            "{tampered_payload}\t{}",
            crc32c::crc32c(tampered_payload.as_bytes())
        );
        let mut altered = lines.clone();
        altered[0] = tampered;
        std::fs::write(&audit_file, altered.join("\n") + "\n").expect("escribir alterado");
        let result = verify_audit_chain(&audit_file).expect("verify alterado");
        assert!(!result.valid);
        assert_eq!(result.first_invalid, Some(1));
        assert!(
            result
                .reason
                .as_deref()
                .is_some_and(|reason| reason.contains("hash")),
            "motivo: {:?}",
            result.reason
        );

        // Borrado de la segunda entrada: la tercera deja de encadenar.
        let mut deleted = vec![lines[0].clone()];
        deleted.extend(lines[2..].iter().cloned());
        std::fs::write(&audit_file, deleted.join("\n") + "\n").expect("escribir borrado");
        let result = verify_audit_chain(&audit_file).expect("verify borrado");
        assert!(!result.valid);
        assert_eq!(result.first_invalid, Some(2));
        assert!(
            result
                .reason
                .as_deref()
                .is_some_and(|reason| reason.contains("prev_hash")),
            "motivo: {:?}",
            result.reason
        );

        // Reordenacion de dos entradas: la primera movida rompe la cadena.
        let mut reordered = lines.clone();
        reordered.swap(1, 2);
        std::fs::write(&audit_file, reordered.join("\n") + "\n").expect("escribir reordenado");
        let result = verify_audit_chain(&audit_file).expect("verify reordenado");
        assert!(!result.valid);
        assert_eq!(result.first_invalid, Some(2));
    }

    /// AC-0258-02: con audit ON las denegaciones RBAC se registran y la matriz
    /// Read/Write/Admin se respeta.
    #[test]
    // @spec AC-0258-02
    fn test_ac_0258_02_rbac_denials_audited() {
        let (_dir, _path, mut read_db) = open_auth_db("rbac_read");
        read_db.set_audit(true).expect("set_audit");
        read_db.set_role(Role::Read).expect("set_role Read");
        assert!(read_db.insert("items", auth_row(1, "x")).is_err());
        assert!(
            read_db
                .execute("UPDATE items SET name = 'z' WHERE id = 1")
                .is_err()
        );
        assert!(read_db.set_role(Role::Admin).is_err());
        assert_eq!(read_db.current_role(), Role::Read);
        let trail = read_db.audit_trail();
        assert!(
            trail
                .iter()
                .any(|entry| entry.action == "denied" && entry.detail == "insert"),
            "la denegacion de insert debe auditarse: {trail:?}"
        );
        assert!(
            trail
                .iter()
                .any(|entry| entry.action == "denied" && entry.detail == "set_role"),
            "la denegacion de set_role debe auditarse: {trail:?}"
        );
        let rows = read_db.execute("SELECT * FROM items").expect("select");
        assert!(rows.is_empty(), "las escrituras denegadas no mutan");

        let (_dir_w, _path_w, mut write_db) = open_auth_db("rbac_write");
        write_db.set_audit(true).expect("set_audit");
        write_db.set_role(Role::Write).expect("set_role Write");
        write_db
            .insert("items", auth_row(2, "ok"))
            .expect("Write inserta");
        assert!(write_db.set_role(Role::Admin).is_err());
        assert!(write_db.set_audit(false).is_err());
        assert_eq!(write_db.current_role(), Role::Write);
        let write_trail = write_db.audit_trail();
        assert!(
            write_trail.iter().any(|entry| entry.action == "insert"),
            "Write debe auditar sus escrituras: {write_trail:?}"
        );
        assert!(
            write_trail
                .iter()
                .any(|entry| entry.action == "denied" && entry.detail == "set_audit"),
            "la denegacion de set_audit debe auditarse"
        );

        let (_dir_a, _path_a, mut admin_db) = open_auth_db("rbac_admin");
        assert_eq!(admin_db.current_role(), Role::Admin);
        admin_db.set_audit(true).expect("set_audit admin");
        admin_db
            .insert("items", auth_row(3, "admin"))
            .expect("Admin inserta");
        admin_db.set_audit(false).expect("Admin desactiva audit");
    }

    /// AC-0258-03: dos instancias conservan su rol y su audit sin mezclarse.
    #[test]
    // @spec AC-0258-03
    fn test_ac_0258_03_instances_isolated() {
        let dir = tempfile::tempdir().expect("dir");
        let path_a = dir.path().join("inst_a.db");
        let path_b = dir.path().join("inst_b.db");
        let mut instance_a = Database::open(DbConfig::new(&path_a, 64)).expect("open a");
        let mut instance_b = Database::open(DbConfig::new(&path_b, 64)).expect("open b");
        for db in [&mut instance_a, &mut instance_b] {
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
            db.set_audit(true).expect("set_audit");
        }
        instance_a.set_role(Role::Read).expect("rol a");
        instance_b.set_role(Role::Write).expect("rol b");
        assert!(instance_a.insert("items", auth_row(1, "a")).is_err());
        instance_b
            .insert("items", auth_row(1, "b"))
            .expect("insert b");
        assert_eq!(instance_a.current_role(), Role::Read);
        assert_eq!(instance_b.current_role(), Role::Write);
        let file_a = path_a.with_extension("audit.jsonl");
        let file_b = path_b.with_extension("audit.jsonl");
        let verify_a = verify_audit_chain(&file_a).expect("verify a");
        let verify_b = verify_audit_chain(&file_b).expect("verify b");
        assert!(verify_a.valid && verify_b.valid);
        assert_eq!(verify_a.entries, 1);
        assert_eq!(verify_b.entries, 1);
        assert!(
            instance_a
                .audit_trail()
                .iter()
                .all(|entry| entry.action == "denied"),
            "el audit de A solo contiene su denegacion"
        );
        assert!(
            instance_b
                .audit_trail()
                .iter()
                .all(|entry| entry.action == "insert"),
            "el audit de B solo contiene su insercion"
        );
    }
}
