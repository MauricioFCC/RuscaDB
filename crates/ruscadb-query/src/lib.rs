//! # ruscadb-query
//!
//! Query engine de RuscaDB: **RQL** (lexer + parser recursive-descent) y su IR
//! tipado. Especificación: `specs/query_language.md` (SPEC-0005).
//!
//! La integración con DataFusion/sqlparser-rs (dialecto completo, grafos y
//! vectores) se planifica como evolución posterior (ADR-001/ADR-007).

#![forbid(unsafe_code)]

pub mod ast;
pub mod lexer;
pub mod limits;
mod parser;
// Spike DataFusion (SPEC-0060): solo tras `--features datafusion`.
#[cfg(feature = "datafusion")]
pub mod provider;

pub use ast::{
    AggFunc, Aggregate, CastType, ColumnRef, CompareOp, ConflictAction, ConflictValue, Cte, Delete,
    Explain, Expr, FrameBound, FrameKind, FrameSpec, GraphPath, HavingCondition, Insert,
    JoinClause, JoinKind, KnnClause, KnnMode, OnConflict, OrderBy, PathDirection, PathHop,
    ProjectedExpr, Projection, RecordRef, RelateConflict, Select, SetOpKind, Statement,
    TraverseClause, Update, WindowFunc, WindowItem, WindowSpec,
};
pub use limits::{
    COMPLEXITY_BUDGET, DEFAULT_TIMEOUT_MILLIS, FULL_SCAN_WARN_THRESHOLD, IMPLICIT_LIMIT,
    MAX_AST_DEPTH,
};
pub use parser::{parse, parse_script, parse_statement};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::Keyword;
    use pretty_assertions::assert_eq;
    use proptest::prelude::*;
    use rstest::rstest;
    use ruscadb_core::RuscaError;

    /// Palabras reservadas de RQL: no pueden usarse como identificadores.
    const RESERVED_IDENTIFIERS: [&str; 50] = [
        "select",
        "from",
        "where",
        "and",
        "or",
        "not",
        "null",
        "limit",
        "knn",
        "traverse",
        "depth",
        "explain",
        "match",
        "order",
        "by",
        "asc",
        "desc",
        "group",
        "count",
        "sum",
        "avg",
        "min",
        "max",
        "as",
        "insert",
        "into",
        "values",
        "update",
        "set",
        "delete",
        "join",
        "on",
        "case",
        "when",
        "then",
        "else",
        "end",
        "in",
        "between",
        "like",
        "ilike",
        "coalesce",
        "nullif",
        "exists",
        "with",
        "recursive",
        "relate",
        "let",
        "return",
        "if",
    ];

    /// Estrategia de identificadores que evita las palabras reservadas.
    ///
    /// Returns:
    ///     Generador de nombres `[a-z]{1,8}` que no son palabras clave.
    fn ident_strategy() -> impl Strategy<Value = String> {
        "[a-z]{1,8}".prop_filter("identificador reservado", |name| {
            !RESERVED_IDENTIFIERS.contains(&name.as_str())
        })
    }

    /// AC-0005-01 — `SELECT` con proyección de columnas.
    /// Escaped quotes: '' -> ' in string literals. pasa  a es utf8
    #[test]
    fn test_escaped_quotes_in_string() {
        let stmt = parse_statement("SELECT * FROM t WHERE name = 'it''s'").expect("parse");
        match stmt {
            Statement::Select(select) => {
                let filter = select.filter.expect("filter");
                match filter {
                    Expr::Compare { right, .. } => {
                        assert_eq!(right.as_ref(), &Expr::Text("it's".to_string()));
                    }
                    _ => panic!("expected Compare"),
                }
            }
            _ => panic!("expected Select"),
        }
    }

    #[test]
    // @spec AC-0005-01
    fn test_ac_0005_01_parse_simple_select() {
        let query = parse("SELECT a, b FROM t").expect("parse");
        assert_eq!(
            query.projection,
            Projection::Columns(vec!["a".to_string(), "b".to_string()])
        );
        assert_eq!(query.from, "t");
        assert_eq!(query.filter, None);
        assert_eq!(query.limit, None);
    }

    /// AC-0005-02 — `WHERE` con `AND` de dos comparaciones.
    #[test]
    // @spec AC-0005-02
    fn test_ac_0005_02_parse_where_and() {
        let query = parse("SELECT * FROM t WHERE a = 1 AND b < 2").expect("parse");
        let expected = Expr::And(
            Box::new(Expr::Compare {
                left: Box::new(Expr::Column("a".to_string())),
                op: CompareOp::Eq,
                right: Box::new(Expr::Int(1)),
            }),
            Box::new(Expr::Compare {
                left: Box::new(Expr::Column("b".to_string())),
                op: CompareOp::Lt,
                right: Box::new(Expr::Int(2)),
            }),
        );
        assert_eq!(query.filter, Some(expected));
    }

    /// AC-0005-03 — `LIMIT` numérico.
    #[test]
    // @spec AC-0005-03
    fn test_ac_0005_03_parse_limit() {
        let query = parse("SELECT * FROM t LIMIT 10").expect("parse");
        assert_eq!(query.limit, Some(10));
    }

    /// AC-0005-04 — entrada inválida devuelve `ParseError` con posición exacta.
    #[test]
    // @spec AC-0005-04
    fn test_ac_0005_04_parse_error_has_position() {
        let error = parse("SELECT FROM").unwrap_err();
        match error {
            RuscaError::ParseError { position, .. } => assert_eq!(position, 7),
            other => panic!("se esperaba ParseError, se obtuvo {other:?}"),
        }
    }

    /// Todos los operadores de comparación se parsean correctamente.
    #[rstest]
    #[case("a = 1", CompareOp::Eq)]
    #[case("a != 1", CompareOp::NotEq)]
    #[case("a < 1", CompareOp::Lt)]
    #[case("a <= 1", CompareOp::LtEq)]
    #[case("a > 1", CompareOp::Gt)]
    #[case("a >= 1", CompareOp::GtEq)]
    fn test_parse_all_compare_ops(#[case] predicate: &str, #[case] op: CompareOp) {
        let query = parse(&format!("SELECT * FROM t WHERE {predicate}")).expect("parse");
        match query.filter {
            Some(Expr::Compare { op: parsed, .. }) => assert_eq!(parsed, op),
            other => panic!("se esperaba Compare, se obtuvo {other:?}"),
        }
    }

    /// Literales flotantes y de texto.
    #[test]
    fn test_parse_float_and_text_literals() {
        let query = parse("SELECT * FROM t WHERE a = 1.5 AND b = 'x'").expect("parse");
        let expected = Expr::And(
            Box::new(Expr::Compare {
                left: Box::new(Expr::Column("a".to_string())),
                op: CompareOp::Eq,
                right: Box::new(Expr::Float(1.5)),
            }),
            Box::new(Expr::Compare {
                left: Box::new(Expr::Column("b".to_string())),
                op: CompareOp::Eq,
                right: Box::new(Expr::Text("x".to_string())),
            }),
        );
        assert_eq!(query.filter, Some(expected));
    }

    /// Un número con dos puntos decimales es un error léxico en el segundo `.`.
    #[test]
    fn test_number_with_two_dots_is_error() {
        let error = parse("SELECT * FROM t WHERE a = 1.2.3").unwrap_err();
        match error {
            RuscaError::ParseError { message, position } => {
                assert!(
                    message.contains("carácter inesperado"),
                    "mensaje: {message}"
                );
                assert_eq!(position, 29, "el segundo '.' está en la posición 29");
            }
            other => panic!("{other:?}"),
        }
    }

    /// Un entero fuera del rango de `i64` es error (sin overflow silencioso).
    #[test]
    fn test_integer_overflow_is_error() {
        assert!(parse("SELECT * FROM t WHERE a = 99999999999999999999999999").is_err());
        assert!(parse("SELECT * FROM t WHERE a = 9223372036854775807").is_ok());
    }

    /// Un flotante entero conserva el punto decimal en el roundtrip.
    #[test]
    fn test_integral_float_roundtrip() {
        let query = parse("SELECT * FROM t WHERE a = 2.0").expect("parse");
        let text = query.to_string();
        assert!(
            text.contains("2.0"),
            "el texto debe conservar el punto decimal: {text}"
        );
        assert_eq!(parse(&text).expect("reparse"), query);
    }

    /// Un `!` suelto (sin `=`) es un error léxico.
    #[test]
    fn test_lone_bang_is_error() {
        assert!(parse("SELECT * FROM t WHERE a ! 1").is_err());
    }

    /// Una cadena sin cerrar es un error léxico.
    #[test]
    fn test_unterminated_string_is_error() {
        assert!(parse("SELECT * FROM t WHERE a = 'x").is_err());
    }

    /// Tokens sobrantes tras la consulta son un error.
    #[test]
    fn test_trailing_tokens_are_error() {
        assert!(parse("SELECT * FROM t extra").is_err());
    }

    /// Los mensajes de error nombran la palabra clave esperada.
    #[test]
    fn test_error_message_names_expected_keyword() {
        let from_error = parse("SELECT a, b t").unwrap_err();
        match from_error {
            RuscaError::ParseError { message, .. } => assert!(message.contains("FROM")),
            other => panic!("{other:?}"),
        }
        let select_error = parse("foo").unwrap_err();
        match select_error {
            RuscaError::ParseError { message, .. } => assert!(message.contains("SELECT")),
            other => panic!("{other:?}"),
        }
    }

    /// AC-0005-05 — roundtrip `Display → parse`.
    #[test]
    // @spec AC-0005-05
    fn test_ac_0005_05_display_parse_roundtrip() {
        let query = parse("SELECT a, b FROM t WHERE a = 1 AND b < 2 LIMIT 5").expect("parse");
        let text = query.to_string();
        let reparsed = parse(&text).expect("reparse");
        assert_eq!(reparsed, query);
    }

    proptest! {
        /// Propiedad: el parser nunca entra en pánico ante texto arbitrario.
        #[test]
        fn prop_parse_never_panics(input in "\\PC{0,64}") {
            let _ = parse(&input);
        }

        /// Metamórfica: `Display` seguido de `parse` reconstruye el IR.
        #[test]
        fn prop_display_parse_roundtrip(
            columns in prop::collection::vec(ident_strategy(), 1..4),
            table in ident_strategy(),
            limit in prop::option::of(0u64..1000),
        ) {
            let select = Select {
                distinct: false,
                projection: Projection::Columns(columns),
                aggregates: vec![],
                windows: vec![],
                expressions: vec![],
                paths: vec![],
                from_derived: None,
                group_by: vec![],
                having: vec![],
                join: None,
                from: table,
                filter: None,
                knn: None,
                traverse: None,
                order_by: None,
                limit,
                offset: None,
            };
            let text = select.to_string();
            let reparsed = parse(&text).expect("reparse");
            prop_assert_eq!(reparsed, select);
        }
    }

    /// AC-0015-01 — parseo de `KNN`.
    #[test]
    // @spec AC-0015-01
    fn test_ac_0015_01_parse_knn() {
        let statement = parse_statement("SELECT * FROM docs KNN embedding <|5|> [0.1, 0.2, 0.3]")
            .expect("parse");
        let Statement::Select(select) = statement else {
            panic!("se esperaba Statement::Select");
        };
        assert_eq!(
            select.knn,
            Some(KnnClause {
                column: "embedding".to_string(),
                k: 5,
                query: vec![0.1, 0.2, 0.3],
                mode: KnnMode::Auto,
            })
        );
        assert_eq!(select.traverse, None);
        assert_eq!(select.limit, None);
    }

    /// `CASE` dentro de agregados y literales booleanos en `WHERE`.
    #[test]
    fn case_in_aggregate_and_boolean_literals() {
        let select = parse(
            "SELECT SUM(CASE WHEN amount > 0 THEN 1 ELSE 0 END) AS positivos \
             FROM t WHERE active = TRUE",
        )
        .expect("parse");
        let aggregate = select.aggregates.first().expect("agregado");
        assert_eq!(aggregate.func, AggFunc::Sum);
        assert_eq!(aggregate.alias.as_deref(), Some("positivos"));
        assert!(matches!(aggregate.expr, Some(Expr::Case { .. })));
        let text = select.to_string();
        let reparsed = parse(&text).expect("roundtrip");
        assert_eq!(reparsed, select);
        assert!(
            matches!(
                &select.filter,
                Some(Expr::Compare { right, .. }) if **right == Expr::Bool(true)
            ),
            "filtro: {:?}",
            select.filter
        );

        // CASE simple (operando) y ELSE opcional.
        let simple = parse("SELECT COUNT(CASE kind WHEN 'a' THEN 1 END) FROM t WHERE FALSE")
            .expect("case simple");
        assert!(matches!(simple.aggregates[0].expr, Some(Expr::Case { .. })));
        assert!(matches!(simple.filter, Some(Expr::Bool(false))));

        // `WHERE TRUE` sin comparación.
        let bare = parse("SELECT * FROM t WHERE TRUE").expect("bool desnudo");
        assert_eq!(bare.filter, Some(Expr::Bool(true)));

        // Columna booleana desnuda e `IS [NOT] TRUE`.
        let bare_column = parse("SELECT * FROM t WHERE closed").expect("columna bool");
        assert_eq!(bare_column.filter, Some(Expr::Column("closed".to_string())));
        let is_not = parse("SELECT * FROM t WHERE closed IS NOT TRUE").expect("is not true");
        assert!(matches!(
            is_not.filter,
            Some(Expr::Compare {
                op: CompareOp::NotEq,
                right,
                ..
            }) if *right == Expr::Bool(true)
        ));

        // CASE sin WHEN es error accionable.
        let error = parse("SELECT SUM(CASE END) FROM t").expect_err("case invalido");
        match error {
            RuscaError::ParseError { message, .. } => {
                assert!(message.contains("WHEN"), "{message}")
            }
            other => panic!("{other:?}"),
        }
    }

    /// `USING <modo>` se parsea sin reservar palabra clave y hace round-trip.
    #[test]
    fn knn_using_mode_roundtrip() {
        for (text, mode) in [
            (
                "SELECT * FROM docs KNN embedding <|3|> [1.0] USING QUANTIZED",
                KnnMode::Quantized,
            ),
            (
                "SELECT * FROM docs KNN embedding <|3|> [1.0] USING filtered",
                KnnMode::Filtered,
            ),
            (
                "SELECT * FROM docs KNN embedding <|3|> [1.0] USING exact",
                KnnMode::Exact,
            ),
            (
                "SELECT * FROM docs KNN embedding <|3|> [1.0] USING auto",
                KnnMode::Auto,
            ),
            (
                "SELECT * FROM docs KNN embedding <|3|> [1.0]",
                KnnMode::Auto,
            ),
        ] {
            let statement = parse_statement(text).expect("parse");
            let Statement::Select(select) = statement else {
                panic!("se esperaba SELECT: {text}");
            };
            let text = select.to_string();
            let knn = select.knn.expect("knn");
            assert_eq!(knn.mode, mode, "modo de {text}");
            let reparsed = parse(&text).expect("reparse");
            assert_eq!(reparsed.knn.expect("knn").mode, mode);
        }

        let error = parse("SELECT * FROM docs KNN embedding <|3|> [1.0] USING turbo")
            .expect_err("modo invalido");
        match error {
            RuscaError::ParseError { message, .. } => {
                assert!(message.contains("QUANTIZED"), "{message}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// AC-0015-02 — parseo de `TRAVERSE`.
    #[test]
    // @spec AC-0015-02
    fn test_ac_0015_02_parse_traverse() {
        let statement =
            parse_statement("SELECT * FROM nodes TRAVERSE edges DEPTH 3").expect("parse");
        let Statement::Select(select) = statement else {
            panic!("se esperaba Statement::Select");
        };
        assert_eq!(
            select.traverse,
            Some(TraverseClause {
                column: "edges".to_string(),
                depth: 3,
            })
        );
        assert_eq!(select.knn, None);
    }

    /// AC-0015-03 — parseo de `EXPLAIN` que envuelve el `Select` interno.
    #[test]
    // @spec AC-0015-03
    fn test_ac_0015_03_parse_explain() {
        let statement = parse_statement("EXPLAIN SELECT * FROM t WHERE a = 1").expect("parse");
        let Statement::Explain(explain) = statement else {
            panic!("se esperaba Statement::Explain");
        };
        assert_eq!(explain.inner.from, "t");
        assert!(matches!(explain.inner.filter, Some(Expr::Compare { .. })));
        assert_eq!(
            parse_statement(&explain.to_string()).expect("reparse"),
            Statement::Explain(explain)
        );
        assert!(
            parse("EXPLAIN SELECT * FROM t").is_err(),
            "parse (solo SELECT) debe rechazar EXPLAIN"
        );
    }

    /// AC-0015-04 — roundtrip `Display → parse` con KNN/TRAVERSE (orden canónico).
    #[test]
    // @spec AC-0015-04
    fn test_ac_0015_04_display_parse_roundtrip_extensions() {
        let query = parse(
            "SELECT a, b FROM t WHERE a = 1 KNN emb <|3|> [1, 2.5] TRAVERSE edges DEPTH 2 LIMIT 7",
        )
        .expect("parse");
        let text = query.to_string();
        assert_eq!(
            text,
            "SELECT a, b FROM t WHERE a = 1 KNN emb <|3|> [1.0, 2.5] TRAVERSE edges DEPTH 2 LIMIT 7"
        );
        assert_eq!(parse(&text).expect("reparse"), query);
    }

    /// AC-0015-05 — formas mal formadas devuelven `ParseError`.
    #[test]
    // @spec AC-0015-05
    fn test_ac_0015_05_malformed_extensions_are_errors() {
        let cases = [
            "SELECT * FROM t KNN embedding <|x|> []",
            "SELECT * FROM t KNN embedding <||> []",
            "SELECT * FROM t KNN embedding <|3|> [1, 2",
            "SELECT * FROM t KNN embedding <|3|> [x]",
            "SELECT * FROM t TRAVERSE edges",
            "SELECT * FROM t TRAVERSE edges DEPTH x",
            "SELECT * FROM t TRAVERSE edges DEPTH",
            "SELECT * FROM t TRAVERSE edges DEPTH 70000",
        ];
        for input in cases {
            let error = parse_statement(input).unwrap_err();
            assert!(
                matches!(error, RuscaError::ParseError { .. }),
                "input: {input} -> {error:?}"
            );
        }
        let missing_depth = parse_statement("SELECT * FROM t TRAVERSE edges").unwrap_err();
        match missing_depth {
            RuscaError::ParseError { message, .. } => assert!(message.contains("DEPTH")),
            other => panic!("{other:?}"),
        }
    }

    /// Un vector de consulta vacío es válido.
    #[test]
    fn test_knn_empty_vector_is_valid() {
        let select = parse("SELECT * FROM t KNN embedding <|0|> []").expect("parse");
        assert_eq!(select.knn.expect("knn").query, Vec::<f64>::new());
    }

    /// Un `|` suelto (sin `>`) es un error léxico de la familia `|>`.
    #[test]
    fn test_lone_pipe_is_error() {
        let error = parse("SELECT * FROM t WHERE a | 1").unwrap_err();
        match error {
            RuscaError::ParseError { message, .. } => {
                assert!(message.contains("|>"), "mensaje: {message}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// `as_str` cubre las nuevas palabras clave.
    #[test]
    fn test_extension_keywords_as_str() {
        assert_eq!(Keyword::Knn.as_str(), "KNN");
        assert_eq!(Keyword::Traverse.as_str(), "TRAVERSE");
        assert_eq!(Keyword::Depth.as_str(), "DEPTH");
        assert_eq!(Keyword::Explain.as_str(), "EXPLAIN");
        assert_eq!(Keyword::Match.as_str(), "MATCH");
    }

    /// `MATCH(col, 'texto')` se parsea como predicado de `WHERE`.
    #[test]
    fn test_parse_match_predicate() {
        let query = parse("SELECT * FROM t WHERE MATCH(titulo, 'gato negro')").expect("parse");
        assert_eq!(
            query.filter,
            Some(Expr::Match {
                column: "titulo".to_string(),
                query: "gato negro".to_string(),
            })
        );
    }

    /// `MATCH` es componible con comparaciones mediante `AND`.
    #[test]
    fn test_parse_match_composes_with_and() {
        let query = parse("SELECT * FROM t WHERE a > 1 AND MATCH(titulo, 'gato')").expect("parse");
        let expected = Expr::And(
            Box::new(Expr::Compare {
                left: Box::new(Expr::Column("a".to_string())),
                op: CompareOp::Gt,
                right: Box::new(Expr::Int(1)),
            }),
            Box::new(Expr::Match {
                column: "titulo".to_string(),
                query: "gato".to_string(),
            }),
        );
        assert_eq!(query.filter, Some(expected));
    }

    /// `MATCH` sobrevive al roundtrip `Display → parse`.
    #[test]
    fn test_match_display_parse_roundtrip() {
        let query =
            parse("SELECT titulo FROM t WHERE MATCH(titulo, 'gato') LIMIT 3").expect("parse");
        assert_eq!(
            query.to_string(),
            "SELECT titulo FROM t WHERE MATCH(titulo, 'gato') LIMIT 3"
        );
        assert_eq!(parse(&query.to_string()).expect("reparse"), query);
    }

    /// Formas mal formadas de `MATCH` devuelven `ParseError` con posición.
    #[test]
    fn test_malformed_match_is_error() {
        let cases = [
            "SELECT * FROM t WHERE MATCH titulo, 'gato')",
            "SELECT * FROM t WHERE MATCH(titulo 'gato')",
            "SELECT * FROM t WHERE MATCH(titulo, gato)",
            "SELECT * FROM t WHERE MATCH(titulo, 'gato'",
        ];
        for input in cases {
            let error = parse(input).unwrap_err();
            assert!(
                matches!(error, RuscaError::ParseError { .. }),
                "input: {input} -> {error:?}"
            );
        }
    }

    /// AC-0040-01 — parseo de `GROUP BY` + agregados en la proyección y roundtrip.
    #[test]
    // @spec AC-0040-01
    fn test_ac_0040_01_parse_group_by() {
        let select = parse("SELECT a, COUNT(*) FROM t GROUP BY a").expect("parse");
        assert_eq!(
            select.group_by,
            vec!["a".to_string()],
            "GROUP BY a debe poblar group_by"
        );
        assert_eq!(
            select.projection,
            Projection::Columns(vec!["a".to_string()])
        );
        assert_eq!(
            select.aggregates,
            vec![Aggregate {
                func: AggFunc::CountStar,
                column: None,
                alias: None,
                expr: None,
            }]
        );
        let canonical = "SELECT a, COUNT(*) FROM t GROUP BY a";
        assert_eq!(select.to_string(), canonical);
        assert_eq!(parse(canonical).expect("reparse"), select);
    }

    /// AC-0040-01 (extensión) — agregados variados, orden canónico y alias.
    #[test]
    // @spec AC-0040-01
    fn test_ac_0040_01_parse_aggregates_and_alias() {
        let query = parse(
            "SELECT b, SUM(a), AVG(a), MIN(a), MAX(a), COUNT(a) FROM t GROUP BY b ORDER BY b DESC LIMIT 3",
        )
        .expect("parse");
        assert_eq!(query.group_by, vec!["b".to_string()]);
        assert_eq!(query.aggregates.len(), 5);
        assert_eq!(query.aggregates[0].func, AggFunc::Sum);
        assert_eq!(query.aggregates[0].column.as_deref(), Some("a"));
        assert_eq!(query.limit, Some(3));
        let canonical = "SELECT b, SUM(a), AVG(a), MIN(a), MAX(a), COUNT(a) FROM t GROUP BY b ORDER BY b DESC LIMIT 3";
        assert_eq!(query.to_string(), canonical);
        assert_eq!(parse(canonical).expect("reparse"), query);

        let aliased = parse("SELECT COUNT(*) AS total FROM t").expect("parse");
        assert_eq!(aliased.aggregates[0].alias.as_deref(), Some("total"));
        assert_eq!(aliased.to_string(), "SELECT COUNT(*) AS total FROM t");
        assert_eq!(parse(&aliased.to_string()).expect("reparse"), aliased);
    }

    /// Formas mal formadas de agregados y `GROUP BY` devuelven `ParseError`.
    #[test]
    // @spec AC-0040-01
    fn test_ac_0040_01_malformed_aggregates_are_errors() {
        let cases = [
            "SELECT SUM(*) FROM t",
            "SELECT COUNT(a FROM t",
            "SELECT COUNT FROM t",
            "SELECT a FROM t GROUP BY",
            "SELECT a FROM t GROUP a",
        ];
        for input in cases {
            let error = parse(input).unwrap_err();
            assert!(
                matches!(error, RuscaError::ParseError { .. }),
                "input: {input} -> {error:?}"
            );
        }
    }

    /// AC-0036-01 — parseo de `ORDER BY <col> [ASC|DESC]` y roundtrip canónico.
    #[test]
    // @spec AC-0036-01
    fn test_ac_0036_01_parse_order_by() {
        let ascending = parse("SELECT * FROM t ORDER BY a").expect("parse");
        assert_eq!(
            ascending.order_by,
            Some(OrderBy {
                column: "a".to_string(),
                desc: false,
            })
        );

        let explicit = parse("SELECT * FROM t ORDER BY a ASC").expect("parse");
        assert_eq!(explicit.order_by, ascending.order_by);

        let descending = parse("SELECT a FROM t ORDER BY a DESC LIMIT 2").expect("parse");
        assert_eq!(
            descending.order_by,
            Some(OrderBy {
                column: "a".to_string(),
                desc: true,
            })
        );
        assert_eq!(descending.limit, Some(2));

        let canonical = parse("SELECT a FROM t WHERE a > 1 ORDER BY a DESC LIMIT 3")
            .expect("parse")
            .to_string();
        assert_eq!(
            canonical,
            "SELECT a FROM t WHERE a > 1 ORDER BY a DESC LIMIT 3"
        );
        assert_eq!(
            parse(&canonical).expect("reparse").to_string(),
            canonical,
            "Display → parse debe ser idempotente con ORDER BY"
        );
    }

    /// `ORDER BY` aparece tras `TRAVERSE` y antes de `LIMIT` (orden canónico).
    #[test]
    fn test_order_by_canonical_position() {
        let query = parse("SELECT * FROM nodes TRAVERSE edges DEPTH 2 ORDER BY a DESC LIMIT 5")
            .expect("parse");
        assert_eq!(
            query.to_string(),
            "SELECT * FROM nodes TRAVERSE edges DEPTH 2 ORDER BY a DESC LIMIT 5"
        );
    }

    /// Formas mal formadas de `ORDER BY` devuelven `ParseError` con posición.
    #[test]
    fn test_malformed_order_by_is_error() {
        let cases = [
            "SELECT * FROM t ORDER a",
            "SELECT * FROM t ORDER BY",
            "SELECT * FROM t ORDER BY a DESC DESC",
            "SELECT * FROM t ORDER BY a LIMIT",
        ];
        for input in cases {
            let error = parse(input).unwrap_err();
            assert!(
                matches!(error, RuscaError::ParseError { .. }),
                "input: {input} -> {error:?}"
            );
        }
    }

    proptest! {
        /// Metamórfica: roundtrip `Display → parse` con cláusulas aleatorias.
        #[test]
        fn prop_display_parse_roundtrip_with_extensions(
            columns in prop::collection::vec(ident_strategy(), 1..4),
            table in ident_strategy(),
            knn_column in ident_strategy(),
            k in 0u64..1000,
            query in prop::collection::vec(0.0f64..1000.0, 0..4),
            traverse_column in ident_strategy(),
            depth in 0u16..1000,
            limit in prop::option::of(0u64..1000),
        ) {
            let select = Select {
                distinct: false,
                projection: Projection::Columns(columns),
                aggregates: vec![],
                windows: vec![],
                expressions: vec![],
                paths: vec![],
                from_derived: None,
                group_by: vec![],
                having: vec![],
                join: None,
                from: table,
                filter: None,
                knn: Some(KnnClause { column: knn_column, k, query, mode: KnnMode::Auto }),
                traverse: Some(TraverseClause { column: traverse_column, depth }),
                order_by: None,
                limit,
                offset: None,
            };
            let text = select.to_string();
            let reparsed = parse(&text).expect("reparse");
            prop_assert_eq!(reparsed, select);
        }

        /// Metamórfica: roundtrip `Display → parse_statement` para `EXPLAIN`.
        #[test]
        fn prop_explain_display_parse_roundtrip(
            table in ident_strategy(),
            filter_column in ident_strategy(),
            filter_value in 0i64..1000,
        ) {
            let select = Select {
                distinct: false,
                projection: Projection::All,
                aggregates: vec![],
                windows: vec![],
                expressions: vec![],
                paths: vec![],
                from_derived: None,
                group_by: vec![],
                having: vec![],
                join: None,
                from: table,
                filter: Some(Expr::Compare {
                    left: Box::new(Expr::Column(filter_column)),
                    op: CompareOp::Eq,
                    right: Box::new(Expr::Int(filter_value)),
                }),
                knn: None,
                traverse: None,
                order_by: None,
                limit: None,
                offset: None,
            };
            let statement = Statement::Explain(Explain { inner: Box::new(select) });
            let text = statement.to_string();
            let reparsed = parse_statement(&text).expect("reparse");
            prop_assert_eq!(reparsed, statement);
        }

        /// Metamórfica: roundtrip `Display → parse` de `MATCH` con texto arbitrario.
        #[test]
        fn prop_match_display_parse_roundtrip(
            table in ident_strategy(),
            column in ident_strategy(),
            query in "[a-zA-Z0-9 ]{0,24}",
        ) {
            let select = Select {
                distinct: false,
                projection: Projection::All,
                aggregates: vec![],
                windows: vec![],
                expressions: vec![],
                paths: vec![],
                from_derived: None,
                group_by: vec![],
                having: vec![],
                join: None,
                from: table,
                filter: Some(Expr::Match { column, query }),
                knn: None,
                traverse: None,
                order_by: None,
                limit: None,
                offset: None,
            };
            let text = select.to_string();
            let reparsed = parse(&text).expect("reparse");
            prop_assert_eq!(reparsed, select);
        }

        /// Metamórfica: roundtrip `Display → parse` con `ORDER BY` aleatorio.
        #[test]
        fn prop_order_by_display_parse_roundtrip(
            table in ident_strategy(),
            column in ident_strategy(),
            desc in any::<bool>(),
            limit in prop::option::of(0u64..1000),
        ) {
            let select = Select {
                distinct: false,
                projection: Projection::All,
                aggregates: vec![],
                windows: vec![],
                expressions: vec![],
                paths: vec![],
                from_derived: None,
                group_by: vec![],
                having: vec![],
                join: None,
                from: table,
                filter: None,
                knn: None,
                traverse: None,
                order_by: Some(OrderBy { column, desc }),
                limit,
                offset: None,
            };
            let text = select.to_string();
            let reparsed = parse(&text).expect("reparse");
            prop_assert_eq!(reparsed, select);
        }
    }

    /// Parsea `INSERT` multi-fila y comprueba el IR canónico.
    #[test]
    fn test_parse_insert_multi_row() {
        let statement =
            parse_statement("INSERT INTO t (a, b) VALUES (1, 'x'), (2, 'y')").expect("parse");
        let Statement::Insert(insert) = statement else {
            panic!("se esperaba Statement::Insert");
        };
        assert_eq!(insert.table, "t");
        assert_eq!(insert.columns, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(insert.rows.len(), 2);
        assert_eq!(
            insert.rows[0],
            vec![Expr::Int(1), Expr::Text("x".to_string())]
        );
        assert_eq!(
            insert.to_string(),
            "INSERT INTO t (a, b) VALUES (1, 'x'), (2, 'y')"
        );
    }

    /// Parsea `UPDATE` con `SET` múltiple y `WHERE`.
    #[test]
    fn test_parse_update_set_where() {
        let statement = parse_statement("UPDATE t SET b = 'z', a = 4 WHERE a = 1").expect("parse");
        let Statement::Update(update) = statement else {
            panic!("se esperaba Statement::Update");
        };
        assert_eq!(update.table, "t");
        assert_eq!(update.assignments.len(), 2);
        assert_eq!(update.assignments[0].0, "b");
        assert!(matches!(update.filter, Some(Expr::Compare { .. })));
        assert_eq!(
            update.to_string(),
            "UPDATE t SET b = 'z', a = 4 WHERE a = 1"
        );
    }

    /// Parsea `DELETE FROM ... [WHERE ...]` (con y sin filtro).
    #[test]
    fn test_parse_delete_with_and_without_where() {
        let with = parse_statement("DELETE FROM t WHERE a = 2").expect("parse");
        let Statement::Delete(delete) = with else {
            panic!("se esperaba Statement::Delete");
        };
        assert_eq!(delete.table, "t");
        assert!(delete.filter.is_some());
        assert_eq!(delete.to_string(), "DELETE FROM t WHERE a = 2");

        let without = parse_statement("DELETE FROM t").expect("parse");
        let Statement::Delete(delete) = without else {
            panic!("se esperaba Statement::Delete");
        };
        assert_eq!(delete.filter, None);
        assert_eq!(delete.to_string(), "DELETE FROM t");
    }

    /// Formas DML mal formadas devuelven `ParseError` con posición.
    #[test]
    fn test_malformed_dml_is_error() {
        let cases = [
            "INSERT t (a) VALUES (1)",
            "INSERT INTO t (a) (1)",
            "INSERT INTO t (a) VALUES (1, 2)",
            "INSERT INTO t (a, VALUES (1, 2)",
            "UPDATE t SET",
            "UPDATE t b = 1",
            "UPDATE t SET b = c",
            "DELETE t",
            "DELETE FROM t WHERE",
        ];
        for input in cases {
            let error = parse_statement(input).unwrap_err();
            assert!(
                matches!(error, RuscaError::ParseError { .. }),
                "input: {input} -> {error:?}"
            );
        }
    }

    /// AC-0043-05 — roundtrip `Display → parse` de las tres formas DML.
    #[test]
    // @spec AC-0043-05
    fn test_ac_0043_05_display_parse_roundtrip_dml() {
        let cases = [
            "INSERT INTO t (a, b) VALUES (1, 'x'), (2, 'y')",
            "INSERT INTO docs (id, score) VALUES (7, 1.5)",
            "UPDATE t SET b = 'z' WHERE a = 1",
            "UPDATE t SET a = 2, b = 'q'",
            "DELETE FROM t WHERE a = 2",
            "DELETE FROM t",
        ];
        for input in cases {
            let first = parse_statement(input).expect("parse");
            let text = first.to_string();
            let second = parse_statement(&text).expect("reparse");
            assert_eq!(first, second, "roundtrip DML falló para {input:?}");
        }
    }

    /// Parsea los operadores documentales `->` (simple/anidado) y `@>`.
    #[test]
    fn test_parse_document_operators() {
        let extract = parse("SELECT * FROM t WHERE doc -> 'a.b' > 3").expect("parse");
        let Some(Expr::Compare { left, .. }) = extract.filter else {
            panic!("se esperaba Compare con DocExtract");
        };
        assert_eq!(
            *left,
            Expr::DocExtract {
                column: "doc".to_string(),
                path: vec!["a".to_string(), "b".to_string()],
            }
        );

        let contains =
            parse("SELECT * FROM t WHERE doc @> '{\"tags\":[\"gato\"]}'").expect("parse");
        assert_eq!(
            contains.filter,
            Some(Expr::DocContains {
                column: "doc".to_string(),
                json: "{\"tags\":[\"gato\"]}".to_string(),
            })
        );
    }

    /// Formas mal formadas de los operadores documentales son `ParseError`.
    #[test]
    fn test_malformed_document_operators_are_errors() {
        let cases = [
            "SELECT * FROM t WHERE doc -> 'a'",
            "SELECT * FROM t WHERE doc -> a = 1",
            "SELECT * FROM t WHERE doc -> '' = 1",
            "SELECT * FROM t WHERE doc -> 'a..b' = 1",
            "SELECT * FROM t WHERE doc @> 1",
            "SELECT * FROM t WHERE 1 @> '{}'",
        ];
        for input in cases {
            let error = parse(input).unwrap_err();
            assert!(
                matches!(error, RuscaError::ParseError { .. }),
                "input: {input} -> {error:?}"
            );
        }
    }

    /// AC-0044-05 — roundtrip `Display → parse` de los operadores documentales.
    #[test]
    // @spec AC-0044-05
    fn test_ac_0044_05_display_parse_roundtrip_doc_ops() {
        let cases = [
            "SELECT * FROM t WHERE doc -> 'a' = 1",
            "SELECT * FROM t WHERE doc -> 'nested.n' > 3 LIMIT 2",
            "SELECT * FROM t WHERE doc @> '{\"tags\":[\"gato\"]}'",
            "SELECT * FROM t WHERE a = 1 AND doc -> 'x' != 'y'",
        ];
        for input in cases {
            let first = parse(input).expect("parse");
            let text = first.to_string();
            let second = parse(&text).expect("reparse");
            assert_eq!(first, second, "roundtrip documental falló para {input:?}");
        }
    }

    proptest! {
        /// Metamórfica: el roundtrip `Display → parse_statement` cubre `INSERT`.
        #[test]
        fn prop_insert_display_parse_roundtrip(
            table in ident_strategy(),
            width in 1usize..4,
            values in prop::collection::vec(-1_000_000i64..1_000_000, 1..16),
        ) {
            let columns: Vec<String> = (0..width).map(|i| format!("c{i}")).collect();
            let rows: Vec<Vec<Expr>> = values
                .chunks_exact(width)
                .map(|chunk| chunk.iter().map(|value| Expr::Int(*value)).collect())
                .collect();
            prop_assume!(!rows.is_empty());
            let statement = Statement::Insert(Insert {
                table,
                columns,
                rows,
                returning: None,
                on_conflict: None,
            });
            let text = statement.to_string();
            let reparsed = parse_statement(&text).expect("reparse");
            prop_assert_eq!(reparsed, statement);
        }

        /// Metamórfica: el roundtrip cubre `UPDATE` y `DELETE`.
        #[test]
        fn prop_update_delete_display_parse_roundtrip(
            table in ident_strategy(),
            column in ident_strategy(),
            value in -1_000_000i64..1_000_000,
            filter_value in -1_000_000i64..1_000_000,
        ) {
            let filter = Expr::Compare {
                left: Box::new(Expr::Column(column.clone())),
                op: CompareOp::Eq,
                right: Box::new(Expr::Int(filter_value)),
            };
            let update = Statement::Update(Update {
                table: table.clone(),
                assignments: vec![(column.clone(), Expr::Int(value))],
                filter: Some(filter.clone()),
                returning: None,
            });
            let reparsed_update = parse_statement(&update.to_string()).expect("reparse update");
            prop_assert_eq!(reparsed_update, update);

            let delete = Statement::Delete(Delete {
                table,
                filter: Some(filter),
                returning: None,
            });
            let reparsed_delete = parse_statement(&delete.to_string()).expect("reparse delete");
            prop_assert_eq!(reparsed_delete, delete);
        }

        /// Metamórfica: `Display → parse` con `DocExtract` de ruta aleatoria.
        #[test]
        fn prop_doc_extract_display_parse_roundtrip(
            table in ident_strategy(),
            column in ident_strategy(),
            segments in prop::collection::vec("[a-z]{1,6}", 1..4),
            value in -1_000_000i64..1_000_000,
        ) {
            let select = Select {
                distinct: false,
                projection: Projection::All,
                aggregates: vec![],
                windows: vec![],
                expressions: vec![],
                paths: vec![],
                from_derived: None,
                group_by: vec![],
                having: vec![],
                join: None,
                from: table,
                filter: Some(Expr::Compare {
                    left: Box::new(Expr::DocExtract { column, path: segments }),
                    op: CompareOp::Eq,
                    right: Box::new(Expr::Int(value)),
                }),
                knn: None,
                traverse: None,
                order_by: None,
                limit: None,
                offset: None,
            };
            let text = select.to_string();
            let reparsed = parse(&text).expect("reparse");
            prop_assert_eq!(reparsed, select);
        }
    }

    /// AC-0096-03 — `OFFSET` parsea, canoniza y falla ruidoso si está mal formado.
    #[test] // @spec AC-0096-03
    fn test_ac_0096_03_offset_parses_and_rejects_malformed() {
        // Canonización `LIMIT n OFFSET m` + roundtrip Display→parse.
        let statement = parse("SELECT * FROM t ORDER BY a LIMIT 2 OFFSET 1").expect("parse");
        let text = statement.to_string();
        assert!(
            text.contains("LIMIT 2 OFFSET 1"),
            "Display debe conservar LIMIT/OFFSET: {text}"
        );
        assert_eq!(parse(&text).expect("reparse"), statement);

        // `OFFSET` sin `LIMIT` (semántica Postgres) también es válido.
        let only = parse("SELECT * FROM t OFFSET 2").expect("offset sin limit");
        assert_eq!(only.to_string(), "SELECT * FROM t OFFSET 2");

        // Mal formado: falta el número o el token no es un entero.
        assert!(
            parse("SELECT * FROM t LIMIT 1 OFFSET").is_err(),
            "OFFSET sin número debe ser ParseError"
        );
        assert!(
            parse("SELECT * FROM t OFFSET x").is_err(),
            "OFFSET no numérico debe ser ParseError"
        );
    }

    /// AC-0097-03 — `SELECT DISTINCT` parsea, canoniza y hace roundtrip.
    #[test] // @spec AC-0097-03
    fn test_ac_0097_03_distinct_parses_and_displays() {
        let statement = parse("SELECT DISTINCT a, b FROM t WHERE a = 1").expect("parse");
        let text = statement.to_string();
        assert!(
            text.starts_with("SELECT DISTINCT "),
            "Display debe canonizar SELECT DISTINCT: {text}"
        );
        assert_eq!(parse(&text).expect("reparse"), statement);

        // Sin DISTINCT el flag queda en false (cero regresión).
        let plain = parse("SELECT a FROM t").expect("parse plain");
        assert!(!plain.distinct, "sin DISTINCT el flag debe ser false");
        assert!(!plain.to_string().contains("DISTINCT"));
    }

    /// AC-0099-03 — `LEFT [OUTER] JOIN` y `INNER JOIN` parsean y canonizan.
    #[test] // @spec AC-0099-03
    fn test_ac_0099_03_left_join_parses_and_displays() {
        let left = parse("SELECT * FROM a LEFT JOIN b ON b.x = a.y").expect("left join");
        assert_eq!(
            left.join.as_ref().map(|join| join.kind),
            Some(JoinKind::Left),
            "LEFT JOIN debe fijar JoinKind::Left"
        );
        assert!(left.to_string().contains("LEFT JOIN b ON"), "{left}");

        // `LEFT OUTER JOIN` canoniza a `LEFT JOIN`.
        let outer = parse("SELECT * FROM a LEFT OUTER JOIN b ON b.x = a.y").expect("left outer");
        assert_eq!(outer.to_string(), left.to_string(), "LEFT OUTER ≡ LEFT");

        // `INNER JOIN` canoniza a `JOIN` (cero regresión).
        let inner = parse("SELECT * FROM a INNER JOIN b ON b.x = a.y").expect("inner join");
        assert_eq!(
            inner.join.as_ref().map(|join| join.kind),
            Some(JoinKind::Inner)
        );
        assert!(inner.to_string().contains(" JOIN b ON"), "{inner}");
        assert_eq!(parse(&inner.to_string()).expect("reparse"), inner);

        // `LEFT` sin `JOIN` es ParseError.
        assert!(parse("SELECT * FROM a LEFT b").is_err());
    }

    /// AC-0102-03 — `RETURNING` parsea, canoniza y falla ruidoso si está vacío.
    #[test] // @spec AC-0102-03
    fn test_ac_0102_03_returning_parses_and_displays() {
        // INSERT con lista de columnas + roundtrip.
        let insert =
            parse_statement("INSERT INTO t (a) VALUES (1) RETURNING a").expect("insert returning");
        assert!(insert.to_string().ends_with("RETURNING a"), "{insert}");
        assert_eq!(
            parse_statement(&insert.to_string()).expect("reparse"),
            insert
        );

        // `RETURNING *` se canoniza como `*`.
        let star = parse_statement("INSERT INTO t (a) VALUES (1) RETURNING *")
            .expect("insert returning *");
        assert!(star.to_string().ends_with("RETURNING *"), "{star}");

        // UPDATE y DELETE con RETURNING.
        let update = parse_statement("UPDATE t SET a = 2 WHERE a = 1 RETURNING a, b")
            .expect("update returning");
        assert!(update.to_string().contains("RETURNING a, b"), "{update}");
        let delete = parse_statement("DELETE FROM t RETURNING *").expect("delete returning");
        assert!(delete.to_string().ends_with("RETURNING *"), "{delete}");

        // `RETURNING` sin columnas es ParseError.
        assert!(parse_statement("DELETE FROM t RETURNING").is_err());
    }

    /// AC-0103-04 — `RIGHT`/`FULL`/`CROSS JOIN` parsean y canonizan.
    #[test] // @spec AC-0103-04
    fn test_ac_0103_04_outer_and_cross_join_parse_and_display() {
        for (text, kind, expected) in [
            (
                "SELECT * FROM a RIGHT JOIN b ON b.x = a.y",
                JoinKind::Right,
                "RIGHT JOIN b ON",
            ),
            (
                "SELECT * FROM a RIGHT OUTER JOIN b ON b.x = a.y",
                JoinKind::Right,
                "RIGHT JOIN b ON",
            ),
            (
                "SELECT * FROM a FULL JOIN b ON b.x = a.y",
                JoinKind::Full,
                "FULL JOIN b ON",
            ),
            (
                "SELECT * FROM a CROSS JOIN b",
                JoinKind::Cross,
                "CROSS JOIN b",
            ),
        ] {
            let select = parse(text).expect("parse join");
            let join = select.join.clone().expect("cláusula JOIN");
            assert_eq!(join.kind, kind, "{text}");
            assert!(
                select.to_string().contains(expected),
                "{text} => {}",
                select
            );
            assert_eq!(parse(&select.to_string()).expect("reparse"), select);
        }

        // CROSS JOIN no tiene lados `ON`.
        let cross = parse("SELECT * FROM a CROSS JOIN b").expect("cross");
        let join = cross.join.expect("join");
        assert!(join.left.is_none() && join.right.is_none());

        // `RIGHT` sin `JOIN` es ParseError.
        assert!(parse("SELECT * FROM a RIGHT b").is_err());
    }
}
