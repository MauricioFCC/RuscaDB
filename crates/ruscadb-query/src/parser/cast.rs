use super::*;

impl Parser {
    /// Parsea `CAST(expr AS tipo)`.
    pub(super) fn parse_cast(&mut self) -> Result<Expr, RuscaError> {
        self.advance(); // cast
        self.expect_token(&Token::LParen, &format!("{EXPECTED_PREFIX}'(' tras CAST"))?;
        let expr = self.parse_expr()?;
        self.expect_keyword(Keyword::As)?;
        let target = match self.expect_ident()?.to_ascii_lowercase().as_str() {
            "int" | "integer" => CastType::Int,
            "float" | "double" | "real" => CastType::Float,
            "text" | "string" | "varchar" => CastType::Text,
            "bool" | "boolean" => CastType::Bool,
            other => return Err(self.error(format!("tipo de CAST desconocido: {other}"))),
        };
        self.expect_token(
            &Token::RParen,
            &format!("{EXPECTED_PREFIX}')' para cerrar CAST"),
        )?;
        Ok(Expr::Cast {
            expr: Box::new(expr),
            target,
        })
    }

    /// Parsea `(expr, expr, ...)` para `COALESCE`/`NULLIF`/`IN`.
    pub(super) fn parse_call_list(&mut self) -> Result<Vec<Expr>, RuscaError> {
        self.expect_token(
            &Token::LParen,
            &format!("{EXPECTED_PREFIX}'(' para la lista de expresiones"),
        )?;
        let mut items = Vec::new();
        if self.peek() == Some(&Token::RParen) {
            self.advance();
            return Ok(items);
        }
        loop {
            items.push(self.parse_expr()?);
            if self.peek() == Some(&Token::Comma) {
                self.advance();
            } else {
                break;
            }
        }
        self.expect_token(
            &Token::RParen,
            &format!("{EXPECTED_PREFIX}')' para cerrar la lista"),
        )?;
        Ok(items)
    }
}
