//! Lexer de RQL: convierte texto en una secuencia de tokens con posición.

use ruscadb_core::RuscaError;

/// Palabra clave reservada de RQL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keyword {
    /// `SELECT`
    Select,
    /// `FROM`
    From,
    /// `WHERE`
    Where,
    /// `AND`
    And,
    /// `OR`
    Or,
    /// `NOT`
    Not,
    /// `NULL`
    Null,
    /// `IN`
    In,
    /// `BETWEEN`
    Between,
    /// `LIKE`
    Like,
    /// `ILIKE`
    ILike,
    /// `COALESCE`
    Coalesce,
    /// `NULLIF`
    Nullif,
    /// `UNION`
    Union,
    /// `INTERSECT`
    Intersect,
    /// `EXCEPT`
    Except,
    /// `ALL`
    All,
    /// `EXISTS`
    Exists,
    /// `LIMIT`
    Limit,
    /// `KNN`
    Knn,
    /// `TRAVERSE`
    Traverse,
    /// `DEPTH`
    Depth,
    /// `EXPLAIN`
    Explain,
    /// `ANALYZE` (refresca estadísticas de tabla, SPEC-0206).
    Analyze,
    /// `MATCH` (búsqueda full-text dentro del `WHERE`).
    Match,
    /// `ORDER`
    Order,
    /// `BY`
    By,
    /// `ASC`
    Asc,
    /// `DESC`
    Desc,
    /// `GROUP`
    Group,
    /// `COUNT` (agregado).
    Count,
    /// `SUM` (agregado).
    Sum,
    /// `AVG` (agregado).
    Avg,
    /// `MIN` (agregado).
    Min,
    /// `MAX` (agregado).
    Max,
    /// `AS`
    As,
    /// `INSERT` (DML).
    Insert,
    /// `INTO` (DML).
    Into,
    /// `VALUES` (DML).
    Values,
    /// `UPDATE` (DML).
    Update,
    /// `SET` (DML).
    Set,
    /// `DELETE` (DML).
    Delete,
    /// `DROP` (SPEC-0209: DROP INDEX/TABLE).
    Drop,
    /// `INDEX` (SPEC-0209).
    Index,
    /// `TABLE` (SPEC-0209).
    Table,
    /// `JOIN` (SPEC-0052: solo `INNER JOIN` con una igualdad).
    Join,
    /// `ON` (condición del `JOIN`, SPEC-0052).
    On,
    /// `HAVING` (filtro post-agregación, SPEC-0051).
    Having,
    /// `OFFSET` (paginación, SPEC-0096).
    Offset,
    /// `DISTINCT` (proyección deduplicada, SPEC-0097).
    Distinct,
    /// `LEFT` (`LEFT JOIN`, SPEC-0099).
    Left,
    /// `OUTER` (`LEFT OUTER JOIN`, SPEC-0099).
    Outer,
    /// `INNER` (`INNER JOIN`, SPEC-0099).
    Inner,
    /// `RETURNING` (DML devuelve filas, SPEC-0102).
    Returning,
    /// `RIGHT` (`RIGHT JOIN`, SPEC-0103).
    Right,
    /// `FULL` (`FULL JOIN`, SPEC-0103).
    Full,
    /// `CROSS` (`CROSS JOIN`, SPEC-0103).
    Cross,
    /// `CASE` (expresión condicional, SPEC-0182).
    Case,
    /// `WHEN` (rama de `CASE`).
    When,
    /// `THEN` (resultado de una rama `CASE`).
    Then,
    /// `ELSE` (rama por defecto de `CASE`).
    Else,
    /// `END` (cierre de `CASE`).
    End,
    /// `WITH` (CTE, SPEC-0163).
    With,
    /// `RECURSIVE` (`WITH RECURSIVE`, SPEC-0163).
    Recursive,
    /// `RELATE` (arista de grafo, SPEC-0185).
    Relate,
    /// `LET` (variable de script, SPEC-0186).
    Let,
    /// `RETURN` (resultado de script, SPEC-0186).
    Return,
    /// `IF` (expresión condicional, SPEC-0186).
    If,
}

impl Keyword {
    /// Texto canónico de la palabra clave.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Select => "SELECT",
            Self::From => "FROM",
            Self::Where => "WHERE",
            Self::And => "AND",
            Self::Or => "OR",
            Self::Not => "NOT",
            Self::Null => "NULL",
            Self::In => "IN",
            Self::Between => "BETWEEN",
            Self::Like => "LIKE",
            Self::ILike => "ILIKE",
            Self::Coalesce => "COALESCE",
            Self::Nullif => "NULLIF",
            Self::Union => "UNION",
            Self::Intersect => "INTERSECT",
            Self::Except => "EXCEPT",
            Self::All => "ALL",
            Self::Exists => "EXISTS",
            Self::Limit => "LIMIT",
            Self::Knn => "KNN",
            Self::Traverse => "TRAVERSE",
            Self::Depth => "DEPTH",
            Self::Explain => "EXPLAIN",
            Self::Analyze => "ANALYZE",
            Self::Match => "MATCH",
            Self::Order => "ORDER",
            Self::By => "BY",
            Self::Asc => "ASC",
            Self::Desc => "DESC",
            Self::Group => "GROUP",
            Self::Count => "COUNT",
            Self::Sum => "SUM",
            Self::Avg => "AVG",
            Self::Min => "MIN",
            Self::Max => "MAX",
            Self::As => "AS",
            Self::Insert => "INSERT",
            Self::Into => "INTO",
            Self::Values => "VALUES",
            Self::Update => "UPDATE",
            Self::Set => "SET",
            Self::Delete => "DELETE",
            Self::Drop => "DROP",
            Self::Index => "INDEX",
            Self::Table => "TABLE",
            Self::Join => "JOIN",
            Self::On => "ON",
            Self::Having => "HAVING",
            Self::Offset => "OFFSET",
            Self::Distinct => "DISTINCT",
            Self::Left => "LEFT",
            Self::Outer => "OUTER",
            Self::Inner => "INNER",
            Self::Returning => "RETURNING",
            Self::Right => "RIGHT",
            Self::Full => "FULL",
            Self::Cross => "CROSS",
            Self::Case => "CASE",
            Self::When => "WHEN",
            Self::Then => "THEN",
            Self::Else => "ELSE",
            Self::End => "END",
            Self::With => "WITH",
            Self::Recursive => "RECURSIVE",
            Self::Relate => "RELATE",
            Self::Let => "LET",
            Self::Return => "RETURN",
            Self::If => "IF",
        }
    }

    /// Reconoce una palabra clave a partir de su forma en minúsculas.
    ///
    /// Args:
    ///     word: Palabra en minúsculas.
    ///
    /// Returns:
    ///     La palabra clave, o `None` si no es reservada.
    pub fn from_lowercase(word: &str) -> Option<Self> {
        match word {
            "select" => Some(Self::Select),
            "from" => Some(Self::From),
            "where" => Some(Self::Where),
            "and" => Some(Self::And),
            "or" => Some(Self::Or),
            "not" => Some(Self::Not),
            "null" => Some(Self::Null),
            "in" => Some(Self::In),
            "between" => Some(Self::Between),
            "like" => Some(Self::Like),
            "ilike" => Some(Self::ILike),
            "coalesce" => Some(Self::Coalesce),
            "nullif" => Some(Self::Nullif),
            "union" => Some(Self::Union),
            "intersect" => Some(Self::Intersect),
            "except" => Some(Self::Except),
            "all" => Some(Self::All),
            "exists" => Some(Self::Exists),
            "limit" => Some(Self::Limit),
            "knn" => Some(Self::Knn),
            "traverse" => Some(Self::Traverse),
            "depth" => Some(Self::Depth),
            "explain" => Some(Self::Explain),
            "analyze" => Some(Self::Analyze),
            "match" => Some(Self::Match),
            "order" => Some(Self::Order),
            "by" => Some(Self::By),
            "asc" => Some(Self::Asc),
            "desc" => Some(Self::Desc),
            "group" => Some(Self::Group),
            "count" => Some(Self::Count),
            "sum" => Some(Self::Sum),
            "avg" => Some(Self::Avg),
            "min" => Some(Self::Min),
            "max" => Some(Self::Max),
            "as" => Some(Self::As),
            "insert" => Some(Self::Insert),
            "into" => Some(Self::Into),
            "values" => Some(Self::Values),
            "update" => Some(Self::Update),
            "set" => Some(Self::Set),
            "delete" => Some(Self::Delete),
            "drop" => Some(Self::Drop),
            "index" => Some(Self::Index),
            "table" => Some(Self::Table),
            "join" => Some(Self::Join),
            "on" => Some(Self::On),
            "having" => Some(Self::Having),
            "offset" => Some(Self::Offset),
            "distinct" => Some(Self::Distinct),
            "left" => Some(Self::Left),
            "outer" => Some(Self::Outer),
            "inner" => Some(Self::Inner),
            "returning" => Some(Self::Returning),
            "right" => Some(Self::Right),
            "full" => Some(Self::Full),
            "cross" => Some(Self::Cross),
            "case" => Some(Self::Case),
            "when" => Some(Self::When),
            "then" => Some(Self::Then),
            "else" => Some(Self::Else),
            "end" => Some(Self::End),
            "with" => Some(Self::With),
            "recursive" => Some(Self::Recursive),
            "relate" => Some(Self::Relate),
            "let" => Some(Self::Let),
            "return" => Some(Self::Return),
            "if" => Some(Self::If),
            _ => None,
        }
    }
}

/// Token léxico de RQL.
#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    /// Palabra clave.
    Keyword(Keyword),
    /// Identificador.
    Ident(String),
    /// Entero.
    Int(i64),
    /// Flotante.
    Float(f64),
    /// Texto entre comillas simples.
    Text(String),
    /// Literal booleano (`TRUE`/`FALSE`).
    Bool(bool),
    /// `*`
    Star,
    /// `,`
    Comma,
    /// `=`
    Eq,
    /// `!=`
    NotEq,
    /// `<`
    Lt,
    /// `<=`
    LtEq,
    /// `>`
    Gt,
    /// `>=`
    GtEq,
    /// `<|` (apertura de la vecindad KNN).
    KnnOpen,
    /// `|>` (cierre de la vecindad KNN).
    KnnClose,
    /// `[`
    LBracket,
    /// `]`
    RBracket,
    /// `(`
    LParen,
    /// `)`
    RParen,
    /// `->` (extracción documental).
    Arrow,
    /// `@>` (contención documental).
    AtGt,
    /// `.` (separador de referencia cualificada `tabla.columna`, SPEC-0052).
    Dot,
    /// `;` (separador de sentencias de un script, SPEC-0186).
    Semicolon,
    /// `<-` (navegación de grafo entrante, SPEC-0185).
    LtArrow,
    /// `$nombre` (variable de sesión, SPEC-0186).
    Variable(String),
    /// Identificador de registro tras `:` (ULID; puede empezar por dígito).
    RecordId(String),
    /// Objeto JSON crudo `{ ... }` (payload de arista, SPEC-0193).
    Json(String),
}

/// Token con su posición (byte) en el texto original.
#[derive(Clone, Debug, PartialEq)]
pub struct Spanned {
    /// Token.
    pub token: Token,
    /// Posición inicial en bytes.
    pub position: usize,
}

impl Spanned {
    fn new(token: Token, position: usize) -> Self {
        Self { token, position }
    }
}

/// Construye un [`RuscaError::ParseError`] con posición.
pub(crate) fn parse_error(message: impl Into<String>, position: usize) -> RuscaError {
    RuscaError::ParseError {
        message: message.into(),
        position,
    }
}

/// Tokeniza el texto de una consulta RQL.
///
/// Args:
///     input: Texto de la consulta.
///
/// Returns:
///     La lista de tokens con posición.
///
/// Errors:
///     [`RuscaError::ParseError`] ante un carácter, número o literal inválido.
pub fn tokenize(input: &str) -> Result<Vec<Spanned>, RuscaError> {
    let mut lexer = Lexer::new(input);
    let mut tokens = Vec::new();
    while let Some(spanned) = lexer.next_token()? {
        tokens.push(spanned);
    }
    Ok(tokens)
}

/// Estado del lexer: texto y cursor de bytes.
struct Lexer<'a> {
    input: &'a str,
    bytes: &'a [u8],
    index: usize,
}

impl<'a> Lexer<'a> {
    /// Crea un lexer sobre el texto dado.
    fn new(input: &'a str) -> Self {
        Self {
            input,
            bytes: input.as_bytes(),
            index: 0,
        }
    }

    /// Devuelve el siguiente token, o `None` al agotar la entrada.
    fn next_token(&mut self) -> Result<Option<Spanned>, RuscaError> {
        while self.index < self.bytes.len() && self.bytes[self.index].is_ascii_whitespace() {
            self.index += 1;
        }
        if self.index >= self.bytes.len() {
            return Ok(None);
        }
        let position = self.index;
        let token = match self.bytes[self.index] {
            b'*' => self.single(Token::Star),
            b',' => self.single(Token::Comma),
            b'=' => self.single(Token::Eq),
            b'!' if self.peek_next() == Some(b'=') => {
                self.index += 2;
                Token::NotEq
            }
            b'!' => return Err(parse_error("se esperaba '!='", position)),
            b'<' => self.consume_lt(),
            b'>' => self.consume_optional_eq(Token::GtEq, Token::Gt),
            b'-' if self.peek_next() == Some(b'>') => {
                self.index += 2;
                Token::Arrow
            }
            b'-' if matches!(self.peek_next(), Some(b'0'..=b'9')) => {
                self.index += 1;
                match self.read_number(position)? {
                    Token::Int(value) => Token::Int(-value),
                    Token::Float(value) => Token::Float(-value),
                    other => other,
                }
            }
            b'-' => return Err(parse_error("se esperaba '->'", position)),
            b'@' if self.peek_next() == Some(b'>') => {
                self.index += 2;
                Token::AtGt
            }
            b'@' => return Err(parse_error("se esperaba '@>'", position)),
            b'|' if self.peek_next() == Some(b'>') => {
                self.index += 2;
                Token::KnnClose
            }
            b'|' => return Err(parse_error("se esperaba '|>'", position)),
            b'[' => self.single(Token::LBracket),
            b']' => self.single(Token::RBracket),
            b'(' => self.single(Token::LParen),
            b')' => self.single(Token::RParen),
            b'{' => self.read_json_object(position)?,
            b';' => self.single(Token::Semicolon),
            b':' => self.consume_colon(position)?,
            b'$' => self.read_variable(position)?,
            b'.' => self.consume_dot(position)?,
            b'\'' => Token::Text(self.read_string(position)?),
            b'0'..=b'9' => self.read_number(position)?,
            byte if byte.is_ascii_alphabetic() || byte == b'_' => self.read_word(),
            other => {
                return Err(parse_error(
                    format!("carácter inesperado '{}'", other as char),
                    position,
                ));
            }
        };
        Ok(Some(Spanned::new(token, position)))
    }

    /// Byte siguiente al cursor, si existe.
    fn peek_next(&self) -> Option<u8> {
        self.bytes.get(self.index + 1).copied()
    }

    /// Consume un token de un byte y avanza.
    fn single(&mut self, token: Token) -> Token {
        self.index += 1;
        token
    }

    /// Consume `.` como separador `tabla.columna` (SPEC-0052).
    ///
    /// Solo es separador cuando le sigue el inicio de un identificador
    /// (letra o `_`); en otro caso se conserva el error histórico
    /// "carácter inesperado '.'" (p. ej. el segundo punto de `1.2.3`).
    fn consume_dot(&mut self, position: usize) -> Result<Token, RuscaError> {
        match self.peek_next() {
            Some(byte) if byte.is_ascii_alphabetic() || byte == b'_' => {
                self.index += 1;
                Ok(Token::Dot)
            }
            _ => Err(parse_error("carácter inesperado '.'", position)),
        }
    }

    /// Consume `<-` (path entrante), `<|` (KNN), `<=` o `<` según el byte.
    fn consume_lt(&mut self) -> Token {
        match self.peek_next() {
            Some(b'-') => {
                self.index += 2;
                Token::LtArrow
            }
            Some(b'|') => {
                self.index += 2;
                Token::KnnOpen
            }
            Some(b'=') => {
                self.index += 2;
                Token::LtEq
            }
            _ => {
                self.index += 1;
                Token::Lt
            }
        }
    }

    /// Consume `:id` de una referencia `tabla:id` (SPEC-0185).
    ///
    /// El identificador puede empezar por dígito (ULID), por lo que no se
    /// reutiliza [`Lexer::read_word`].
    ///
    /// Errors:
    ///     [`RuscaError::ParseError`] si `:` no va seguido de un identificador.
    fn consume_colon(&mut self, position: usize) -> Result<Token, RuscaError> {
        let start = self.index + 1;
        let mut end = start;
        while end < self.bytes.len()
            && (self.bytes[end].is_ascii_alphanumeric() || self.bytes[end] == b'_')
        {
            end += 1;
        }
        if end == start {
            return Err(parse_error(
                "se esperaba un identificador tras ':'",
                position,
            ));
        }
        self.index = end;
        Ok(Token::RecordId(self.input[start..end].to_string()))
    }

    /// Consume `$nombre` como [`Token::Variable`] (SPEC-0186).
    ///
    /// Errors:
    ///     [`RuscaError::ParseError`] si `$` no va seguido de un nombre.
    fn read_variable(&mut self, position: usize) -> Result<Token, RuscaError> {
        let start = self.index + 1;
        let mut end = start;
        while end < self.bytes.len()
            && (self.bytes[end].is_ascii_alphanumeric() || self.bytes[end] == b'_')
        {
            end += 1;
        }
        if end == start {
            return Err(parse_error("se esperaba un nombre tras '$'", position));
        }
        self.index = end;
        Ok(Token::Variable(self.input[start..end].to_string()))
    }

    /// Consume `<=`/`>=` si el siguiente byte es `=`, o `<`/`>` si no.
    fn consume_optional_eq(&mut self, with_eq: Token, without: Token) -> Token {
        if self.peek_next() == Some(b'=') {
            self.index += 2;
            with_eq
        } else {
            self.index += 1;
            without
        }
    }

    /// Lee un identificador o palabra clave.
    fn read_word(&mut self) -> Token {
        let start = self.index;
        while self.index < self.bytes.len()
            && (self.bytes[self.index].is_ascii_alphanumeric() || self.bytes[self.index] == b'_')
        {
            self.index += 1;
        }
        let word = &self.input[start..self.index];
        let lowercase = word.to_ascii_lowercase();
        match lowercase.as_str() {
            "true" => Token::Bool(true),
            "false" => Token::Bool(false),
            _ => Keyword::from_lowercase(&lowercase)
                .map_or_else(|| Token::Ident(word.to_string()), Token::Keyword),
        }
    }

    /// Lee un número entero o flotante, rechazando overflow y no-finitos.
    ///
    /// Acepta notación científica (`1e-05`, `1E+20`) además de la forma
    /// posicional (`1.5`), porque los embeddings reales la usan (SPEC-0212).
    fn read_number(&mut self, position: usize) -> Result<Token, RuscaError> {
        let start = self.index;
        let mut is_float = false;
        let mut has_exponent = false;
        while self.index < self.bytes.len() {
            match self.bytes[self.index] {
                b'0'..=b'9' => self.index += 1,
                b'.' if !is_float && !has_exponent => {
                    is_float = true;
                    self.index += 1;
                }
                b'e' | b'E' if !has_exponent => {
                    has_exponent = true;
                    is_float = true;
                    self.index += 1;
                    if self
                        .bytes
                        .get(self.index)
                        .is_some_and(|byte| *byte == b'+' || *byte == b'-')
                    {
                        self.index += 1;
                    }
                    let exponent_start = self.index;
                    while self.bytes.get(self.index).is_some_and(u8::is_ascii_digit) {
                        self.index += 1;
                    }
                    if self.index == exponent_start {
                        return Err(parse_error("exponente inválido", position));
                    }
                }
                _ => break,
            }
        }
        let text = &self.input[start..self.index];
        if is_float {
            let value: f64 = text
                .parse()
                .map_err(|_| parse_error("número flotante inválido", position))?;
            if !value.is_finite() {
                return Err(parse_error("número flotante no finito", position));
            }
            Ok(Token::Float(value))
        } else {
            let value: i64 = text
                .parse()
                .map_err(|_| parse_error("entero fuera de rango", position))?;
            Ok(Token::Int(value))
        }
    }

    /// Lee un objeto JSON crudo `{ ... }` respetando cadenas y escapes.
    ///
    /// Args:
    ///     position: Posición inicial (para el error).
    ///
    /// Returns:
    ///     El texto crudo, incluidas las llaves exterior.
    ///
    /// Errors:
    ///     [`RuscaError::ParseError`] si el objeto no se cierra.
    fn read_json_object(&mut self, position: usize) -> Result<Token, RuscaError> {
        let start = self.index;
        let mut depth = 0usize;
        let mut in_string = false;
        let mut escaped = false;
        while self.index < self.bytes.len() {
            let byte = self.bytes[self.index];
            if in_string {
                if escaped {
                    escaped = false;
                } else if byte == b'\\' {
                    escaped = true;
                } else if byte == b'"' {
                    in_string = false;
                }
            } else {
                match byte {
                    b'"' => in_string = true,
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            self.index += 1;
                            return Ok(Token::Json(self.input[start..self.index].to_string()));
                        }
                    }
                    _ => {}
                }
            }
            self.index += 1;
        }
        Err(parse_error("objeto JSON sin cerrar", position))
    }

    /// Lee un literal de texto entre comillas simples.
    fn read_string(&mut self, position: usize) -> Result<String, RuscaError> {
        self.index += 1; // skip opening quote pasa a esp utf8
        let mut text = String::new();
        while self.index < self.bytes.len() {
            if self.bytes[self.index] == b'\'' {
                // Escaped quote: '' -> '
                if self.index + 1 < self.bytes.len() && self.bytes[self.index + 1] == b'\'' {
                    text.push('\'');
                    self.index += 2;
                    continue;
                }
                // Closing quote
                self.index += 1;
                return Ok(text);
            }
            // Handle UTF-8: advance by char
            let ch = self.input[self.index..].chars().next().unwrap_or('\0');
            text.push(ch);
            self.index += ch.len_utf8();
        }
        Err(parse_error("cadena sin cerrar", position))
    }
}
