//! Reglas de streaming para `execute_stream` (SPEC-0210/0226).

use ruscadb_core::RuscaError;
use ruscadb_query::{Expr, Select};

/// Indica si un filtro contiene `MATCH` en cualquier nivel lógico.
pub(crate) fn has_match(expression: Option<&Expr>) -> bool {
    match expression {
        Some(Expr::Match { .. }) => true,
        Some(Expr::And(left, right) | Expr::Or(left, right)) => {
            has_match(Some(left)) || has_match(Some(right))
        }
        Some(Expr::Not(inner)) => has_match(Some(inner)),
        _ => false,
    }
}

/// Rechaza las formas que requieren materializar el resultado.
pub(crate) fn reject_non_streamable(select: &Select) -> Result<(), RuscaError> {
    let reason = if select.from_derived.is_some() {
        Some("tabla derivada FROM (subquery)")
    } else if select.join.is_some() {
        Some("JOIN")
    } else if select.knn.is_some() {
        Some("KNN")
    } else if select.traverse.is_some() {
        Some("TRAVERSE")
    } else if has_match(select.filter.as_ref()) {
        Some("MATCH full-text")
    } else if !select.aggregates.is_empty()
        || !select.group_by.is_empty()
        || !select.having.is_empty()
    {
        Some("agregados/GROUP BY/HAVING")
    } else if select.order_by.is_some() && select.limit.is_none() {
        Some("ORDER BY sin LIMIT")
    } else if select.distinct {
        Some("DISTINCT")
    } else if !select.windows.is_empty() {
        Some("ventanas")
    } else if !select.expressions.is_empty() {
        Some("expresiones proyectadas")
    } else if !select.paths.is_empty() {
        Some("paths de grafo")
    } else {
        None
    };
    match reason {
        Some(reason) => Err(RuscaError::TypeMismatch {
            message: format!("execute_stream no soporta {reason}; materializa con execute()"),
        }),
        None => Ok(()),
    }
}
