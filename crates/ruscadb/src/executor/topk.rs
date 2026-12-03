//! Top-k acotado para `ORDER BY ... LIMIT` en streaming (SPEC-0226).

use std::cmp::Ordering;

use ruscadb_core::{ScalarMap, ScalarValue};

use crate::executor::Row;

/// Acumulador de las `k` mejores filas por una clave.
pub(crate) struct TopK {
    limit: usize,
    desc: bool,
    rows: Vec<(ScalarValue, Row)>,
}

impl TopK {
    /// Crea un acumulador para `limit` filas.
    pub(crate) fn new(limit: usize, desc: bool) -> Self {
        Self {
            limit,
            desc,
            rows: Vec::new(),
        }
    }

    /// Añade una fila y recorta al top-k.
    pub(crate) fn push(&mut self, key: ScalarValue, row: Row) {
        self.rows.push((key, row));
        if self.rows.len() > self.limit {
            self.rows
                .sort_by(|left, right| compare_order(&left.0, &right.0, self.desc));
            self.rows.truncate(self.limit);
        }
    }

    /// Devuelve las filas ordenadas, saltando `offset` y tomando `limit`.
    pub(crate) fn into_rows(mut self, offset: usize, limit: usize) -> Vec<Row> {
        self.rows
            .sort_by(|left, right| compare_order(&left.0, &right.0, self.desc));
        self.rows
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(_, row)| row)
            .collect()
    }
}

/// Valor de una columna para ORDER BY (soporta nombre cualificado único).
pub(crate) fn order_value(scalars: &ScalarMap, column: &str) -> ScalarValue {
    if let Some(value) = scalars.get(column) {
        return value.clone();
    }
    let suffix = format!(".{column}");
    let matches: Vec<&String> = scalars
        .keys()
        .filter(|key| key.ends_with(&suffix))
        .collect();
    if matches.len() == 1 {
        scalars
            .get(matches[0])
            .cloned()
            .unwrap_or(ScalarValue::Null)
    } else {
        ScalarValue::Null
    }
}

/// Compara dos valores de ORDER BY (NULL primero, como el executor actual).
pub(crate) fn compare_order(left: &ScalarValue, right: &ScalarValue, desc: bool) -> Ordering {
    let ordering = match (left, right) {
        (ScalarValue::Int(first), ScalarValue::Int(second)) => first.cmp(second),
        (ScalarValue::UInt(first), ScalarValue::UInt(second)) => first.cmp(second),
        (ScalarValue::Float(first), ScalarValue::Float(second)) => {
            first.partial_cmp(second).unwrap_or(Ordering::Less)
        }
        (ScalarValue::Int(number), ScalarValue::Float(other)) => (*number as f64)
            .partial_cmp(other)
            .unwrap_or(Ordering::Less),
        (ScalarValue::Float(other), ScalarValue::Int(number)) => other
            .partial_cmp(&(*number as f64))
            .unwrap_or(Ordering::Less),
        (ScalarValue::Text(first), ScalarValue::Text(second)) => first.cmp(second),
        (ScalarValue::Bool(first), ScalarValue::Bool(second)) => first.cmp(second),
        (ScalarValue::Null, _) => Ordering::Less,
        (_, ScalarValue::Null) => Ordering::Greater,
        _ => Ordering::Equal,
    };
    if desc { ordering.reverse() } else { ordering }
}
