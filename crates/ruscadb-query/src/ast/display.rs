use super::Expr;
use std::fmt;

pub(super) fn write_float(formatter: &mut fmt::Formatter<'_>, value: f64) -> fmt::Result {
    if value.fract() == 0.0 {
        write!(formatter, "{value:.1}")
    } else {
        write!(formatter, "{value}")
    }
}

impl fmt::Display for Expr {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Column(name) => write!(formatter, "{name}"),
            Self::Int(value) => write!(formatter, "{value}"),
            Self::Float(value) => write_float(formatter, *value),
            Self::Text(text) => write!(formatter, "'{text}'"),
            Self::Null => write!(formatter, "NULL"),
            Self::Bool(flag) => write!(formatter, "{}", if *flag { "TRUE" } else { "FALSE" }),
            Self::Case {
                operand,
                branches,
                otherwise,
            } => {
                write!(formatter, "CASE")?;
                if let Some(operand) = operand {
                    write!(formatter, " {operand}")?;
                }
                for (condition, result) in branches {
                    write!(formatter, " WHEN {condition} THEN {result}")?;
                }
                if let Some(otherwise) = otherwise {
                    write!(formatter, " ELSE {otherwise}")?;
                }
                write!(formatter, " END")
            }
            Self::Compare { left, op, right } => {
                write!(formatter, "{left} {} {right}", op.as_str())
            }
            Self::And(left, right) => write!(formatter, "{left} AND {right}"),
            Self::Or(left, right) => write!(formatter, "{left} OR {right}"),
            Self::Not(inner) => write!(formatter, "NOT {inner}"),
            Self::IsNull { expr, negated } => {
                write!(
                    formatter,
                    "{expr} IS {}NULL",
                    if *negated { "NOT " } else { "" }
                )
            }
            Self::InList {
                expr,
                list,
                negated,
            } => {
                write!(
                    formatter,
                    "{expr} {}IN (",
                    if *negated { "NOT " } else { "" }
                )?;
                for (index, item) in list.iter().enumerate() {
                    if index > 0 {
                        write!(formatter, ", ")?;
                    }
                    write!(formatter, "{item}")?;
                }
                write!(formatter, ")")
            }
            Self::Between {
                expr,
                low,
                high,
                negated,
            } => write!(
                formatter,
                "{expr} {}BETWEEN {low} AND {high}",
                if *negated { "NOT " } else { "" }
            ),
            Self::Like {
                expr,
                pattern,
                case_insensitive,
                negated,
            } => write!(
                formatter,
                "{expr} {}{} {pattern}",
                if *negated { "NOT " } else { "" },
                if *case_insensitive { "ILIKE" } else { "LIKE" }
            ),
            Self::InSubquery {
                expr,
                query,
                negated,
            } => write!(
                formatter,
                "{expr} {}IN ({query})",
                if *negated { "NOT " } else { "" }
            ),
            Self::ScalarSubquery(query) => write!(formatter, "({query})"),
            Self::Exists { query, negated } => write!(
                formatter,
                "{}EXISTS ({query})",
                if *negated { "NOT " } else { "" }
            ),
            Self::Coalesce(items) => {
                write!(formatter, "COALESCE(")?;
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        write!(formatter, ", ")?;
                    }
                    write!(formatter, "{item}")?;
                }
                write!(formatter, ")")
            }
            Self::Nullif(left, right) => write!(formatter, "NULLIF({left}, {right})"),
            Self::Cast { expr, target } => {
                write!(formatter, "CAST({expr} AS {target:?})")
            }
            Self::Concat(items) => {
                write!(formatter, "CONCAT(")?;
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        write!(formatter, ", ")?;
                    }
                    write!(formatter, "{item}")?;
                }
                write!(formatter, ")")
            }
            Self::Match { column, query } => write!(formatter, "MATCH({column}, '{query}')"),
            Self::DocExtract { column, path } => {
                write!(formatter, "{column} -> '{}'", path.join("."))
            }
            Self::DocContains { column, json } => write!(formatter, "{column} @> '{json}'"),
        }
    }
}
