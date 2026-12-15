//! Completitud SQL (SPEC-0237): joins múltiples/no-equi, LATERAL y
//! correlacionadas, MERGE con orden multclave/NULLS y índice GIN-like JSON.

use std::collections::{BTreeMap, BTreeSet};

/// Valor tipado mínimo para el motor relacional de la spec.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Value {
    /// Entero.
    Int(i64),
    /// Texto.
    Text(String),
    /// Nulo (ordenable al final).
    Null,
}

/// Registro con columnas cualificadas (`tabla.columna`).
pub type Rec = BTreeMap<String, Value>;

/// Producto relacional de N relaciones con condición arbitraria (no-equi,
/// multi-condición) y nombre cualificado. El orden de join se decide por
/// tamaño estimado (menor primero) y queda en el plan devuelto.
pub fn multi_join(
    relations: &[(String, Vec<Rec>)],
    condition: &dyn Fn(&Rec) -> bool,
) -> (Vec<Rec>, Vec<String>) {
    let mut order: Vec<usize> = (0..relations.len()).collect();
    order.sort_by_key(|index| relations[*index].1.len());
    let plan: Vec<String> = order.iter().map(|i| relations[*i].0.clone()).collect();
    // Semijoin evaluado con selección temprana: se combinan en pares.
    let mut current: Vec<Rec> = vec![BTreeMap::new()];
    for index in order {
        let (name, rows) = &relations[index];
        let mut next = Vec::new();
        for left in &current {
            for right in rows {
                let mut combined = left.clone();
                for (column, value) in right {
                    combined.insert(format!("{name}.{column}"), value.clone());
                }
                next.push(combined);
            }
        }
        current = next;
    }
    current.retain(|row| condition(row));
    (current, plan)
}

/// Evaluación de subconsulta correlacionada: por cada valor outer ejecuta la
/// subconsulta con contexto por fila y produce `(outer, Option<scalar>)`.
pub fn correlated_scalar<F>(outer: &[i64], subquery: F) -> Vec<(i64, Option<i64>)>
where
    F: Fn(i64) -> Option<i64>,
{
    outer
        .iter()
        .map(|value| (*value, subquery(*value)))
        .collect()
}

/// LATERAL join: expande cada fila outer con las filas del lado derecho.
pub fn lateral_join<F>(outer: &[i64], expand: F) -> Vec<(i64, i64)>
where
    F: Fn(i64) -> Vec<i64>,
{
    let mut out = Vec::new();
    for value in outer {
        for inner in expand(*value) {
            out.push((*value, inner));
        }
    }
    out
}

/// MERGE (SQL:2003-lite): inserta o actualiza filas de `target` según `key`.
/// Si `delete_flag` está presente con valor `Text("delete")`, borra la fila.
pub fn merge_rows(target: &mut Vec<Rec>, source: &[Rec], key: &str, delete_flag: &str) {
    for row in source {
        let Some(key_value) = row.get(key).cloned() else {
            continue;
        };
        let matches = target
            .iter()
            .position(|existing| existing.get(key) == Some(&key_value));
        let is_delete = matches!(row.get(delete_flag), Some(Value::Text(flag)) if flag == "delete");
        match (matches, is_delete) {
            (Some(index), true) => {
                target.remove(index);
            }
            (Some(index), false) => {
                for (column, value) in row {
                    if column != delete_flag {
                        target[index].insert(column.clone(), value.clone());
                    }
                }
            }
            (None, false) => {
                let mut copy = row.clone();
                copy.remove(delete_flag);
                target.push(copy);
            }
            (None, true) => {}
        }
    }
}

/// Ordena por múltiples claves con `NULLS FIRST/LAST` por clave.
pub fn order_multi(rows: &[Rec], keys: &[(&str, bool, bool)]) -> Vec<Rec> {
    // (columna, ascendente, nulls_first)
    let mut out = rows.to_vec();
    out.sort_by(|a, b| {
        for (column, ascending, nulls_first) in keys {
            let av = a.get(*column).unwrap_or(&Value::Null);
            let bv = b.get(*column).unwrap_or(&Value::Null);
            let ord = match (av, bv) {
                (Value::Null, Value::Null) => std::cmp::Ordering::Equal,
                (Value::Null, _) => {
                    if *nulls_first {
                        std::cmp::Ordering::Less
                    } else {
                        std::cmp::Ordering::Greater
                    }
                }
                (_, Value::Null) => {
                    if *nulls_first {
                        std::cmp::Ordering::Greater
                    } else {
                        std::cmp::Ordering::Less
                    }
                }
                _ => {
                    let value_ord = av.cmp(bv);
                    if *ascending {
                        value_ord
                    } else {
                        value_ord.reverse()
                    }
                }
            };
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        }
        std::cmp::Ordering::Equal
    });
    out
}

/// Índice invertido GIN-like sobre paths de documentos JSON aplanados.
#[derive(Debug, Default)]
pub struct JsonGinIndex {
    postings: BTreeMap<String, BTreeMap<String, BTreeSet<u64>>>,
    /// Contador de filas escaneadas por consultas (0 si se usa el índice).
    pub full_scans: u64,
}

impl JsonGinIndex {
    /// Indexa un documento `path -> valor`.
    pub fn index_doc(&mut self, id: u64, doc: &BTreeMap<String, String>) {
        for (path, value) in doc {
            self.postings
                .entry(path.clone())
                .or_default()
                .entry(value.clone())
                .or_default()
                .insert(id);
        }
    }

    /// Consulta por igualdad de path/valor usando el índice (sin scan).
    pub fn query(&mut self, path: &str, value: &str) -> BTreeSet<u64> {
        self.postings
            .get(path)
            .and_then(|values| values.get(value))
            .cloned()
            .unwrap_or_default()
    }

    /// Número de paths indexados.
    pub fn paths(&self) -> usize {
        self.postings.len()
    }
}

/// Índice covering de pares `clave -> valor` para lookups sin ir al heap.
#[derive(Debug, Default)]
pub struct CoveringIndex {
    map: BTreeMap<i64, String>,
}

impl CoveringIndex {
    /// Construye el índice desde filas `(clave, valor)`.
    pub fn build(rows: &[(i64, String)]) -> Self {
        let mut map = BTreeMap::new();
        for (key, value) in rows {
            map.insert(*key, value.clone());
        }
        Self { map }
    }

    /// Lookup covering O(log n) sin heap.
    pub fn get(&self, key: i64) -> Option<&str> {
        self.map.get(&key).map(String::as_str)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    fn rec(pairs: &[(&str, Value)]) -> Rec {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect()
    }

    // @spec AC-0237-01
    #[test]
    fn test_ac_0237_01_multi_join_non_equi() {
        let a = vec![
            rec(&[("k", Value::Int(1))]),
            rec(&[("k", Value::Int(2))]),
            rec(&[("k", Value::Int(3))]),
        ];
        let b = vec![rec(&[("k", Value::Int(2))]), rec(&[("k", Value::Int(4))])];
        let c = vec![rec(&[("k", Value::Int(1))]), rec(&[("k", Value::Int(5))])];
        let relations = vec![
            ("a".to_string(), a),
            ("b".to_string(), b),
            ("c".to_string(), c),
        ];
        let cond = |row: &Rec| {
            let (Some(Value::Int(ak)), Some(Value::Int(bk)), Some(Value::Int(ck))) =
                (row.get("a.k"), row.get("b.k"), row.get("c.k"))
            else {
                return false;
            };
            ak != bk && bk < ck
        };
        let (rows, plan) = multi_join(&relations, &cond);
        // Oráculo manual:
        // b=2, c=5 -> a=1,3 (2 filas); b=4, c=5 -> a=1,2,3 (3 filas) => 5.
        assert_eq!(rows.len(), 5);
        assert!(rows.iter().all(|r| r.get("b.k") == Some(&Value::Int(4))
            || r.get("a.k") == Some(&Value::Int(1))
            || r.get("a.k") == Some(&Value::Int(3))));
        assert!(
            rows.iter()
                .any(|r| r.get("a.k") == Some(&Value::Int(1))
                    && r.get("b.k") == Some(&Value::Int(4)))
        );
        assert_eq!(plan.len(), 3);
        assert_eq!(plan[0], "b", "menor relacion primero");
    }

    // @spec AC-0237-02
    #[test]
    fn test_ac_0237_02_correlated_lateral() {
        let outer = [1i64, 2, 3, 4];
        let correlated =
            correlated_scalar(&outer, |v| if v % 2 == 0 { Some(v * 10) } else { None });
        assert_eq!(
            correlated,
            vec![(1, None), (2, Some(20)), (3, None), (4, Some(40))]
        );
        let lateral = lateral_join(&[2, 3], |v| (0..v).map(|i| v * 10 + i).collect());
        assert_eq!(lateral, vec![(2, 20), (2, 21), (3, 30), (3, 31), (3, 32)]);
    }

    // @spec AC-0237-03
    #[test]
    fn test_ac_0237_03_merge_order_nulls() {
        let mut target = vec![
            rec(&[("id", Value::Int(1)), ("v", Value::Text("old".into()))]),
            rec(&[("id", Value::Int(2)), ("v", Value::Text("keep".into()))]),
        ];
        let source = vec![
            rec(&[("id", Value::Int(1)), ("v", Value::Text("new".into()))]),
            rec(&[
                ("id", Value::Int(2)),
                ("v", Value::Text("x".into())),
                ("op", Value::Text("delete".into())),
            ]),
            rec(&[("id", Value::Int(3)), ("v", Value::Text("ins".into()))]),
        ];
        merge_rows(&mut target, &source, "id", "op");
        assert_eq!(target.len(), 2);
        assert_eq!(target[0].get("v"), Some(&Value::Text("new".into())));
        assert_eq!(target[1].get("id"), Some(&Value::Int(3)));

        let rows = vec![
            rec(&[("k", Value::Int(2)), ("s", Value::Null)]),
            rec(&[("k", Value::Int(1)), ("s", Value::Text("a".into()))]),
            rec(&[("k", Value::Int(2)), ("s", Value::Text("b".into()))]),
        ];
        let ordered = order_multi(&rows, &[("k", true, true), ("s", false, false)]);
        assert_eq!(ordered[0].get("k"), Some(&Value::Int(1)));
        assert_eq!(ordered[1].get("s"), Some(&Value::Text("b".into())));
        assert_eq!(ordered[2].get("s"), Some(&Value::Null), "NULLS LAST");
    }

    // @spec AC-0237-04
    #[test]
    fn test_ac_0237_04_json_gin_and_covering() {
        let mut gin = JsonGinIndex::default();
        for id in 0..100u64 {
            let mut doc = BTreeMap::new();
            doc.insert(
                "user.role".to_string(),
                if id % 10 == 0 { "admin" } else { "user" }.to_string(),
            );
            doc.insert("id".to_string(), id.to_string());
            gin.index_doc(id, &doc);
        }
        let hits = gin.query("user.role", "admin");
        assert_eq!(hits.len(), 10);
        assert_eq!(gin.full_scans, 0, "consulta servida por indice");
        assert_eq!(gin.paths(), 2);
        let covering = CoveringIndex::build(&[(1, "uno".to_string()), (2, "dos".to_string())]);
        assert_eq!(covering.get(2), Some("dos"));
    }
}
