//! API publica de sentencias preparadas (SPEC-0184).
//!
//! `prepare` valida marcadores (`?`/`$n`) y fija el texto; `execute_prepared`
//! solo acepta valores (`ParamValue`), nunca SQL concatenado. Para `SELECT`
//! simples con marcadores `$n` se reutiliza el AST parseado una sola vez y se
//! sustituyen los valores en el IR (SPEC-0211); `?`/DML caen al render de
//! literales escapados.

use ruscadb_core::RuscaError;
use ruscadb_query::{
    ConflictAction, ConflictValue, Delete, Expr, Insert, Select, Statement, Update, parse_statement,
};

use crate::database::Database;
use crate::executor::Row;
use crate::prepared_real::{ParamType, ParamValue, PreparedStmtReal};

/// Handle opaco de una sentencia preparada.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedHandle {
    inner: PreparedStmtReal,
    ast: Option<Statement>,
}

impl PreparedHandle {
    /// Texto validado de la consulta.
    ///
    /// Returns:
    ///     SQL original (sin bind).
    pub fn query(&self) -> &str {
        self.inner.query()
    }

    /// Numero de parametros esperados.
    ///
    /// Returns:
    ///     Aridad.
    pub fn param_count(&self) -> usize {
        self.inner.param_count()
    }

    /// Clave estable de cache de plan (FNV-1a 64).
    ///
    /// Returns:
    ///     Hash de la consulta normalizada.
    pub fn plan_cache_key(&self) -> u64 {
        self.inner.plan_cache_key()
    }

    /// Indica si el handle reutiliza un AST parametrizado (SPEC-0211).
    ///
    /// Returns:
    ///     `true` para `SELECT`/DML simples con marcadores `?` o `$n`.
    pub fn ast_reused(&self) -> bool {
        self.ast.is_some()
    }
}

impl Database {
    /// Prepara una consulta sin declarar tipos (cada parametro acepta
    /// `Int`/`Float`/`Text`/`Bool`/`NULL`).
    ///
    /// Args:
    ///     sql: Consulta con marcadores `?` o `$1..$n`.
    ///
    /// Returns:
    ///     Handle reutilizable.
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si la consulta esta vacia o los
    ///     marcadores no son contiguos.
    pub fn prepare(&self, sql: &str) -> Result<PreparedHandle, RuscaError> {
        let inner = PreparedStmtReal::prepare_any(sql)
            .map_err(|error| RuscaError::InvalidConfig(format!("prepare: {error}")))?;
        let ast = reusable_ast(sql);
        Ok(PreparedHandle { inner, ast })
    }

    /// Prepara una consulta con tipos declarados por posicion.
    ///
    /// Args:
    ///     sql: Consulta con marcadores.
    ///     types: Tipos esperados (`ParamType`), uno por marcador.
    ///
    /// Returns:
    ///     Handle con validacion de tipos en cada bind.
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si la aridad o los marcadores no
    ///     cuadran.
    pub fn prepare_typed(
        &self,
        sql: &str,
        types: Vec<ParamType>,
    ) -> Result<PreparedHandle, RuscaError> {
        let inner = PreparedStmtReal::prepare_typed(sql, types)
            .map_err(|error| RuscaError::InvalidConfig(format!("prepare: {error}")))?;
        let ast = reusable_ast(sql);
        Ok(PreparedHandle { inner, ast })
    }

    /// Ejecuta una sentencia preparada enlazando valores.
    ///
    /// Args:
    ///     handle: Handle devuelto por [`Self::prepare`].
    ///     params: Valores en el orden de los marcadores.
    ///
    /// Returns:
    ///     Filas del `SELECT` (o vacio para DML sin `RETURNING`).
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si la aridad/tipo no cuadra;
    ///     las del motor al ejecutar la consulta.
    pub fn execute_prepared(
        &mut self,
        handle: &PreparedHandle,
        params: &[ParamValue],
    ) -> Result<Vec<Row>, RuscaError> {
        // Valida aridad/tipos/no-finitos una sola vez antes de elegir el camino.
        let sql = handle
            .inner
            .bind_values(params)
            .map_err(|error| RuscaError::InvalidConfig(format!("bind: {error}")))?;
        if let Some(select) = &handle.ast
            && let Some(bound) = bind_statement(select, params)
        {
            return self.execute_statement_prepared(bound, handle.query());
        }
        self.execute(&sql)
    }
}

/// Intenta parsear una sentencia simple reutilizable con marcadores.
///
/// Normaliza `?` a `$n` fuera de cadenas/comentarios; si el parser no produce
/// un `SELECT`/DML soportado, devuelve `None` y se usa el camino de texto.
fn reusable_ast(sql: &str) -> Option<Statement> {
    let normalized = normalize_question_marks(sql)?;
    match parse_statement(&normalized).ok()? {
        statement @ (Statement::Select(_)
        | Statement::Insert(_)
        | Statement::Update(_)
        | Statement::Delete(_)
        | Statement::SetOp { .. }
        | Statement::With { .. }) => Some(statement),
        _ => None,
    }
}

/// Sustituye parámetros en los nodos `Expr`/subconsultas de la sentencia.
fn bind_statement(statement: &Statement, params: &[ParamValue]) -> Option<Statement> {
    match statement {
        Statement::Select(select) => Some(Statement::Select(bind_select(select, params)?)),
        Statement::Insert(insert) => bind_insert(insert, params),
        Statement::Update(update) => bind_update(update, params),
        Statement::Delete(delete) => bind_delete(delete, params),
        Statement::SetOp { .. } => bind_set_op(statement, params),
        Statement::With { .. } => bind_with(statement, params),
        _ => None,
    }
}

/// Binds `INSERT` (filas y `ON CONFLICT DO UPDATE`).
fn bind_insert(insert: &Insert, params: &[ParamValue]) -> Option<Statement> {
    let mut bound = insert.clone();
    for row in &mut bound.rows {
        for value in row {
            *value = bind_expr(value, params)?;
        }
    }
    if let Some(conflict) = &mut bound.on_conflict
        && let ConflictAction::DoUpdate(assignments) = &mut conflict.action
    {
        for (_, value) in assignments {
            if let ConflictValue::Literal(expression) = value {
                *expression = bind_expr(expression, params)?;
            }
        }
    }
    Some(Statement::Insert(bound))
}

/// Binds `UPDATE` (asignaciones y filtro).
fn bind_update(update: &Update, params: &[ParamValue]) -> Option<Statement> {
    let mut bound = update.clone();
    for (_, value) in &mut bound.assignments {
        *value = bind_expr(value, params)?;
    }
    if let Some(filter) = &update.filter {
        bound.filter = Some(bind_expr(filter, params)?);
    }
    Some(Statement::Update(bound))
}

/// Binds `DELETE` (filtro).
fn bind_delete(delete: &Delete, params: &[ParamValue]) -> Option<Statement> {
    let mut bound = delete.clone();
    if let Some(filter) = &delete.filter {
        bound.filter = Some(bind_expr(filter, params)?);
    }
    Some(Statement::Delete(bound))
}

/// Binds un `Statement::SetOp` recursivamente.
fn bind_set_op(statement: &Statement, params: &[ParamValue]) -> Option<Statement> {
    let Statement::SetOp {
        left,
        op,
        right,
        all,
    } = statement
    else {
        return None;
    };
    Some(Statement::SetOp {
        left: Box::new(bind_statement(left, params)?),
        op: *op,
        right: Box::new(bind_statement(right, params)?),
        all: *all,
    })
}

/// Binds un `Statement::With` (CTEs y cuerpo) recursivamente.
fn bind_with(statement: &Statement, params: &[ParamValue]) -> Option<Statement> {
    let Statement::With { ctes, body } = statement else {
        return None;
    };
    let mut bound = ctes.clone();
    for cte in &mut bound {
        *cte.query = bind_statement(&cte.query, params)?;
    }
    Some(Statement::With {
        ctes: bound,
        body: Box::new(bind_statement(body, params)?),
    })
}

/// Sustituye parámetros en un `SELECT` completo (incluidas subconsultas).
fn bind_select(select: &Select, params: &[ParamValue]) -> Option<Select> {
    let mut bound = select.clone();
    if let Some(filter) = &select.filter {
        bound.filter = Some(bind_expr(filter, params)?);
    }
    if let Some(derived) = &select.from_derived {
        bound.from_derived = Some(Box::new(bind_select(derived, params)?));
    }
    bind_select_clauses(&mut bound, params)?;
    Some(bound)
}

/// Binds proyecciones, HAVING y agregados de un `SELECT`.
fn bind_select_clauses(bound: &mut Select, params: &[ParamValue]) -> Option<()> {
    for expression in &mut bound.expressions {
        expression.expr = bind_expr(&expression.expr, params)?;
    }
    for having in &mut bound.having {
        having.literal = bind_expr(&having.literal, params)?;
    }
    for aggregate in &mut bound.aggregates {
        if let Some(expression) = &aggregate.expr {
            aggregate.expr = Some(bind_expr(expression, params)?);
        }
    }
    Some(())
}

/// Reescribe `?` como `$1..$n` fuera de cadenas y comentarios.
fn normalize_question_marks(sql: &str) -> Option<String> {
    let mut out = String::with_capacity(sql.len() + 8);
    let mut chars = sql.chars().peekable();
    let mut in_string = false;
    let mut in_line_comment = false;
    let mut in_block_comment = false;
    let mut index = 0usize;
    while let Some(ch) = chars.next() {
        if in_line_comment {
            out.push(ch);
            if ch == '\n' {
                in_line_comment = false;
            }
            continue;
        }
        if in_block_comment {
            out.push(ch);
            if ch == '*' && chars.peek() == Some(&'/') {
                out.push(chars.next()?);
                in_block_comment = false;
            }
            continue;
        }
        if in_string {
            out.push(ch);
            if ch == '\'' {
                if chars.peek() == Some(&'\'') {
                    out.push(chars.next()?);
                } else {
                    in_string = false;
                }
            }
            continue;
        }
        match ch {
            '\'' => {
                in_string = true;
                out.push(ch);
            }
            '-' if chars.peek() == Some(&'-') => {
                out.push(ch);
                out.push(chars.next()?);
                in_line_comment = true;
            }
            '/' if chars.peek() == Some(&'*') => {
                out.push(ch);
                out.push(chars.next()?);
                in_block_comment = true;
            }
            '?' => {
                index += 1;
                out.push('$');
                out.push_str(&index.to_string());
            }
            _ => out.push(ch),
        }
    }
    Some(out)
}

/// Sustituye marcadores `$n` de una expresión (sin subconsultas).
fn bind_expr(expr: &Expr, params: &[ParamValue]) -> Option<Expr> {
    if is_structured_expr(expr) {
        return bind_structured_expr(expr, params);
    }
    if let Expr::Case {
        operand,
        branches,
        otherwise,
    } = expr
    {
        return bind_case(operand, branches, otherwise, params);
    }
    let bound = match expr {
        Expr::Column(name) => match placeholder_index(name) {
            Some(index) => param_expr(params, index)?,
            None => expr.clone(),
        },
        Expr::Compare { left, op, right } => Expr::Compare {
            left: Box::new(bind_expr(left, params)?),
            op: *op,
            right: Box::new(bind_expr(right, params)?),
        },
        Expr::And(left, right) => Expr::And(
            Box::new(bind_expr(left, params)?),
            Box::new(bind_expr(right, params)?),
        ),
        Expr::Or(left, right) => Expr::Or(
            Box::new(bind_expr(left, params)?),
            Box::new(bind_expr(right, params)?),
        ),
        Expr::Not(inner) => Expr::Not(Box::new(bind_expr(inner, params)?)),
        Expr::IsNull { expr, negated } => Expr::IsNull {
            expr: Box::new(bind_expr(expr, params)?),
            negated: *negated,
        },
        Expr::InList {
            expr,
            list,
            negated,
        } => Expr::InList {
            expr: Box::new(bind_expr(expr, params)?),
            list: list
                .iter()
                .map(|item| bind_expr(item, params))
                .collect::<Option<Vec<_>>>()?,
            negated: *negated,
        },
        Expr::Between {
            expr,
            low,
            high,
            negated,
        } => Expr::Between {
            expr: Box::new(bind_expr(expr, params)?),
            low: Box::new(bind_expr(low, params)?),
            high: Box::new(bind_expr(high, params)?),
            negated: *negated,
        },
        Expr::Like {
            expr,
            pattern,
            case_insensitive,
            negated,
        } => Expr::Like {
            expr: Box::new(bind_expr(expr, params)?),
            pattern: Box::new(bind_expr(pattern, params)?),
            case_insensitive: *case_insensitive,
            negated: *negated,
        },
        Expr::Coalesce(items) => Expr::Coalesce(
            items
                .iter()
                .map(|item| bind_expr(item, params))
                .collect::<Option<Vec<_>>>()?,
        ),
        Expr::Nullif(left, right) => Expr::Nullif(
            Box::new(bind_expr(left, params)?),
            Box::new(bind_expr(right, params)?),
        ),
        Expr::Int(_)
        | Expr::Float(_)
        | Expr::Text(_)
        | Expr::Null
        | Expr::Bool(_)
        | Expr::Match { .. }
        | Expr::DocExtract { .. }
        | Expr::DocContains { .. } => expr.clone(),
        _ => return None,
    };
    Some(bound)
}

/// `true` si la expresión requiere binding recursivo con subconsultas/listas.
fn is_structured_expr(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Cast { .. }
            | Expr::Concat(_)
            | Expr::InSubquery { .. }
            | Expr::ScalarSubquery(_)
            | Expr::Exists { .. }
    )
}

/// Binds `CAST`, `CONCAT` y subconsultas (`IN`/escalar/`EXISTS`).
fn bind_structured_expr(expr: &Expr, params: &[ParamValue]) -> Option<Expr> {
    match expr {
        Expr::Cast { expr, target } => Some(Expr::Cast {
            expr: Box::new(bind_expr(expr, params)?),
            target: *target,
        }),
        Expr::Concat(items) => Some(Expr::Concat(bind_expr_list(items, params)?)),
        Expr::InSubquery {
            expr,
            query,
            negated,
        } => Some(Expr::InSubquery {
            expr: Box::new(bind_expr(expr, params)?),
            query: Box::new(bind_select(query, params)?),
            negated: *negated,
        }),
        Expr::ScalarSubquery(query) => {
            Some(Expr::ScalarSubquery(Box::new(bind_select(query, params)?)))
        }
        Expr::Exists { query, negated } => Some(Expr::Exists {
            query: Box::new(bind_select(query, params)?),
            negated: *negated,
        }),
        _ => None,
    }
}

/// Binds `CASE operand WHEN .. THEN .. ELSE .. END`.
fn bind_case(
    operand: &Option<Box<Expr>>,
    branches: &[(Expr, Expr)],
    otherwise: &Option<Box<Expr>>,
    params: &[ParamValue],
) -> Option<Expr> {
    let operand = match operand {
        Some(value) => Some(Box::new(bind_expr(value, params)?)),
        None => None,
    };
    let mut bound_branches = Vec::with_capacity(branches.len());
    for (condition, result) in branches {
        bound_branches.push((bind_expr(condition, params)?, bind_expr(result, params)?));
    }
    let otherwise = match otherwise {
        Some(value) => Some(Box::new(bind_expr(value, params)?)),
        None => None,
    };
    Some(Expr::Case {
        operand,
        branches: bound_branches,
        otherwise,
    })
}

/// Binds una lista de expresiones (`CONCAT(...)`).
fn bind_expr_list(items: &[Expr], params: &[ParamValue]) -> Option<Vec<Expr>> {
    items.iter().map(|item| bind_expr(item, params)).collect()
}

/// Índice 0-based de un marcador `$n` (1-based en SQL).
fn placeholder_index(name: &str) -> Option<usize> {
    let digits = name.strip_prefix('$')?;
    let position: usize = digits.parse().ok()?;
    position.checked_sub(1)
}

/// Convierte un parámetro a literal del AST.
fn param_expr(params: &[ParamValue], index: usize) -> Option<Expr> {
    Some(match params.get(index)? {
        ParamValue::Int(value) => Expr::Int(*value),
        ParamValue::Float(value) => Expr::Float(*value),
        ParamValue::Text(value) => Expr::Text(value.clone()),
        ParamValue::Bool(value) => Expr::Bool(*value),
        ParamValue::Null => Expr::Null,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColumnDef, ColumnType, DbConfig, ScalarMap, ScalarValue};
    use pretty_assertions::assert_eq;

    /// AC-0211-02 — el AST se reutiliza y los binds cambian el resultado.
    #[test]
    fn prepared_select_reuses_ast() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("ast.db");
        let mut db = Database::open(DbConfig::new(&path, 64)).expect("open");
        db.create_table(
            "t",
            vec![ColumnDef {
                name: "id".to_string(),
                col_type: ColumnType::Int,
            }],
        )
        .expect("create");
        db.insert(
            "t",
            ScalarMap::from([("id".to_string(), ScalarValue::Int(42))]),
        )
        .expect("insert");
        let handle = db
            .prepare("SELECT * FROM t WHERE id = $1")
            .expect("prepare");
        assert!(handle.ast_reused(), "SELECT $n debe reutilizar AST");
        let rows = db
            .execute_prepared(&handle, &[ParamValue::Int(42)])
            .expect("42");
        assert_eq!(rows.len(), 1);
        let rows = db
            .execute_prepared(&handle, &[ParamValue::Int(7)])
            .expect("7");
        assert!(rows.is_empty());

        let question = db.prepare("SELECT * FROM t WHERE id = ?").expect("?");
        assert!(question.ast_reused(), "? se normaliza a $n");
        let rows = db
            .execute_prepared(&question, &[ParamValue::Int(42)])
            .expect("?");
        assert_eq!(rows.len(), 1);

        // DML también reutiliza AST y respeta aridad/tipos.
        let insert = db
            .prepare("INSERT INTO t (id) VALUES ($1)")
            .expect("insert");
        assert!(insert.ast_reused());
        let affected = db
            .execute_prepared(&insert, &[ParamValue::Int(7)])
            .expect("insert 7");
        assert_eq!(affected.len(), 1);
        assert_eq!(db.execute("SELECT * FROM t").expect("select").len(), 2);

        let update = db
            .prepare("UPDATE t SET id = $1 WHERE id = $2")
            .expect("update");
        assert!(update.ast_reused());
        db.execute_prepared(&update, &[ParamValue::Int(8), ParamValue::Int(7)])
            .expect("update");
        assert_eq!(
            db.execute("SELECT * FROM t WHERE id = 8")
                .expect("select 8")
                .len(),
            1
        );

        let delete = db.prepare("DELETE FROM t WHERE id = $1").expect("delete");
        assert!(delete.ast_reused());
        db.execute_prepared(&delete, &[ParamValue::Int(8)])
            .expect("delete");
        assert!(
            db.execute("SELECT * FROM t WHERE id = 8")
                .expect("select deleted")
                .is_empty()
        );

        // JOIN, agregados y subconsultas también se bindean en el AST.
        db.create_table(
            "u",
            vec![ColumnDef {
                name: "k".to_string(),
                col_type: ColumnType::Int,
            }],
        )
        .expect("create u");
        for id in [42, 7] {
            db.insert(
                "u",
                ScalarMap::from([("k".to_string(), ScalarValue::Int(id))]),
            )
            .expect("insert u");
        }
        let join = db
            .prepare("SELECT * FROM t JOIN u ON t.id = u.k WHERE k = $1")
            .expect("join");
        assert!(join.ast_reused());
        assert_eq!(
            db.execute_prepared(&join, &[ParamValue::Int(42)])
                .expect("join")
                .len(),
            1
        );
        let aggregate = db
            .prepare("SELECT COUNT(*) FROM t WHERE id = $1")
            .expect("aggregate");
        assert!(aggregate.ast_reused());
        assert_eq!(
            db.execute_prepared(&aggregate, &[ParamValue::Int(42)])
                .expect("aggregate")
                .len(),
            1
        );
        let subquery = db
            .prepare("SELECT * FROM t WHERE id IN (SELECT k FROM u WHERE k = $1)")
            .expect("subquery");
        assert!(subquery.ast_reused());
        assert_eq!(
            db.execute_prepared(&subquery, &[ParamValue::Int(42)])
                .expect("subquery")
                .len(),
            1
        );
    }
}
