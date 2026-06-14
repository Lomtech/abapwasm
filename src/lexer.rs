// Lexer — turns raw ABAP source text into a flat list of positioned tokens.
//
// ABAP is case-insensitive for keywords and identifiers, so we uppercase
// keyword matching. Statements are terminated by a period `.`. Every token
// records the 1-based (line, col) where it starts, so the parser can produce
// source-located diagnostics.

use crate::diag::Diag;

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    // Keywords
    Data,
    Type,
    Do,
    Times,
    Enddo,
    Write,
    If,
    Elseif,
    Else,
    Endif,
    While,
    Endwhile,
    Case,
    When,
    Endcase,
    Form,
    Endform,
    Perform,
    Using,
    Changing,
    Types,
    Begin,
    End,
    Table,
    Of,
    Append,
    To,
    Loop,
    Endloop,
    At,
    Read,
    Index,
    Into,
    Describe,
    Lines,
    Clear,
    Try,
    Catch,
    Endtry,
    Raise,
    Exception,
    And,
    Or,
    // Type names / identifiers
    Ident(String),
    // Literals
    Int(i64),
    Str(String), // 'text' literal
    // String concatenation
    AmpAmp, // &&
    // Symbols
    Eq,      // =   (assignment, and equality inside conditions)
    Plus,    // +
    Minus,   // -  (also the separator inside sy-index; parser disambiguates)
    Star,    // *
    Slash,   // /
    LParen,  // (
    RParen,  // )
    Comma,   // ,  (argument separator)
    Dot,     // .  (statement terminator)
    // Comparison operators
    Ne, // <>
    Lt, // <
    Gt, // >
    Le, // <=
    Ge, // >=
    // Structure component selector: a tight `-` between `base` and `field`
    // (no surrounding spaces), as in `person-name` or `sy-index`.
    CompDash,
    Eof,
}

// User-facing token names for diagnostics (instead of the Debug enum variant).
impl std::fmt::Display for Tok {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Tok::Data => write!(f, "keyword 'DATA'"),
            Tok::Type => write!(f, "keyword 'TYPE'"),
            Tok::Do => write!(f, "keyword 'DO'"),
            Tok::Times => write!(f, "keyword 'TIMES'"),
            Tok::Enddo => write!(f, "keyword 'ENDDO'"),
            Tok::Write => write!(f, "keyword 'WRITE'"),
            Tok::If => write!(f, "keyword 'IF'"),
            Tok::Elseif => write!(f, "keyword 'ELSEIF'"),
            Tok::Else => write!(f, "keyword 'ELSE'"),
            Tok::Endif => write!(f, "keyword 'ENDIF'"),
            Tok::While => write!(f, "keyword 'WHILE'"),
            Tok::Endwhile => write!(f, "keyword 'ENDWHILE'"),
            Tok::Case => write!(f, "keyword 'CASE'"),
            Tok::When => write!(f, "keyword 'WHEN'"),
            Tok::Endcase => write!(f, "keyword 'ENDCASE'"),
            Tok::Form => write!(f, "keyword 'FORM'"),
            Tok::Endform => write!(f, "keyword 'ENDFORM'"),
            Tok::Perform => write!(f, "keyword 'PERFORM'"),
            Tok::Using => write!(f, "keyword 'USING'"),
            Tok::Changing => write!(f, "keyword 'CHANGING'"),
            Tok::Types => write!(f, "keyword 'TYPES'"),
            Tok::Begin => write!(f, "keyword 'BEGIN'"),
            Tok::End => write!(f, "keyword 'END'"),
            Tok::Table => write!(f, "keyword 'TABLE'"),
            Tok::Of => write!(f, "keyword 'OF'"),
            Tok::Append => write!(f, "keyword 'APPEND'"),
            Tok::To => write!(f, "keyword 'TO'"),
            Tok::Loop => write!(f, "keyword 'LOOP'"),
            Tok::Endloop => write!(f, "keyword 'ENDLOOP'"),
            Tok::At => write!(f, "keyword 'AT'"),
            Tok::Read => write!(f, "keyword 'READ'"),
            Tok::Index => write!(f, "keyword 'INDEX'"),
            Tok::Into => write!(f, "keyword 'INTO'"),
            Tok::Describe => write!(f, "keyword 'DESCRIBE'"),
            Tok::Lines => write!(f, "keyword 'LINES'"),
            Tok::Clear => write!(f, "keyword 'CLEAR'"),
            Tok::Try => write!(f, "keyword 'TRY'"),
            Tok::Catch => write!(f, "keyword 'CATCH'"),
            Tok::Endtry => write!(f, "keyword 'ENDTRY'"),
            Tok::Raise => write!(f, "keyword 'RAISE'"),
            Tok::Exception => write!(f, "keyword 'EXCEPTION'"),
            Tok::And => write!(f, "keyword 'AND'"),
            Tok::Or => write!(f, "keyword 'OR'"),
            Tok::Ident(s) => write!(f, "identifier '{}'", s),
            Tok::Int(n) => write!(f, "number '{}'", n),
            Tok::Str(_) => write!(f, "string literal"),
            Tok::AmpAmp => write!(f, "'&&'"),
            Tok::Eq => write!(f, "'='"),
            Tok::Plus => write!(f, "'+'"),
            Tok::Minus => write!(f, "'-'"),
            Tok::Star => write!(f, "'*'"),
            Tok::Slash => write!(f, "'/'"),
            Tok::LParen => write!(f, "'('"),
            Tok::RParen => write!(f, "')'"),
            Tok::Comma => write!(f, "','"),
            Tok::Dot => write!(f, "'.'"),
            Tok::Ne => write!(f, "'<>'"),
            Tok::Lt => write!(f, "'<'"),
            Tok::Gt => write!(f, "'>'"),
            Tok::Le => write!(f, "'<='"),
            Tok::Ge => write!(f, "'>='"),
            Tok::CompDash => write!(f, "'-' (component selector)"),
            Tok::Eof => write!(f, "end of input"),
        }
    }
}

// A token kind plus the 1-based source position where it begins.
#[derive(Debug, Clone)]
pub struct Token {
    pub kind: Tok,
    pub line: usize,
    pub col: usize,
}

pub struct Lexer {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    col: usize,
}

impl Lexer {
    pub fn new(src: &str) -> Self {
        Lexer {
            chars: src.chars().collect(),
            pos: 0,
            line: 1,
            col: 1,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    // Consume one character, advancing the line/column counters.
    fn advance(&mut self) -> Option<char> {
        let c = self.chars.get(self.pos).copied();
        if let Some(ch) = c {
            self.pos += 1;
            if ch == '\n' {
                self.line += 1;
                self.col = 1;
            } else {
                self.col += 1;
            }
        }
        c
    }

    fn skip_trivia(&mut self) {
        loop {
            match self.peek() {
                Some(c) if c.is_whitespace() => {
                    self.advance();
                }
                // ABAP line comment: '*' in column 1, or '"' anywhere.
                // For simplicity we treat '"' as comment-to-end-of-line.
                Some('"') => {
                    while let Some(c) = self.peek() {
                        self.advance();
                        if c == '\n' {
                            break;
                        }
                    }
                }
                _ => break,
            }
        }
    }

    pub fn tokenize(&mut self) -> Result<Vec<Token>, Diag> {
        let mut out = Vec::new();
        loop {
            self.skip_trivia();
            // Capture the start position of the next token.
            let (sl, sc) = (self.line, self.col);
            let c = match self.peek() {
                None => {
                    out.push(Token {
                        kind: Tok::Eof,
                        line: sl,
                        col: sc,
                    });
                    return Ok(out);
                }
                Some(c) => c,
            };

            // String literal: 'text', with '' as an escaped single quote.
            if c == '\'' {
                self.advance(); // opening quote
                let mut s = String::new();
                loop {
                    match self.advance() {
                        None => return Err(Diag::new("unterminated string literal", sl, sc)),
                        Some('\'') => {
                            if self.peek() == Some('\'') {
                                self.advance();
                                s.push('\'');
                            } else {
                                break;
                            }
                        }
                        Some(ch) => s.push(ch),
                    }
                }
                out.push(Token {
                    kind: Tok::Str(s),
                    line: sl,
                    col: sc,
                });
                continue;
            }

            if c.is_ascii_digit() {
                let mut n = String::new();
                while let Some(d) = self.peek() {
                    if d.is_ascii_digit() {
                        n.push(d);
                        self.advance();
                    } else {
                        break;
                    }
                }
                let value = n
                    .parse()
                    .map_err(|_| Diag::new(format!("invalid integer literal: {}", n), sl, sc))?;
                out.push(Token {
                    kind: Tok::Int(value),
                    line: sl,
                    col: sc,
                });
                continue;
            }

            // Identifiers / keywords: letters, digits, underscore.
            // `sy-index` lexes as ident(sy) minus ident(index); the parser
            // resolves that structure-field access in parse_factor.
            if c.is_alphabetic() || c == '_' {
                let mut s = String::new();
                while let Some(d) = self.peek() {
                    if d.is_alphanumeric() || d == '_' {
                        s.push(d);
                        self.advance();
                    } else {
                        break;
                    }
                }
                let kind = match s.to_uppercase().as_str() {
                    "DATA" => Tok::Data,
                    "TYPE" => Tok::Type,
                    "DO" => Tok::Do,
                    "TIMES" => Tok::Times,
                    "ENDDO" => Tok::Enddo,
                    "WRITE" => Tok::Write,
                    "IF" => Tok::If,
                    "ELSEIF" => Tok::Elseif,
                    "ELSE" => Tok::Else,
                    "ENDIF" => Tok::Endif,
                    "WHILE" => Tok::While,
                    "ENDWHILE" => Tok::Endwhile,
                    "CASE" => Tok::Case,
                    "WHEN" => Tok::When,
                    "ENDCASE" => Tok::Endcase,
                    "FORM" => Tok::Form,
                    "ENDFORM" => Tok::Endform,
                    "PERFORM" => Tok::Perform,
                    "USING" => Tok::Using,
                    "CHANGING" => Tok::Changing,
                    "TYPES" => Tok::Types,
                    "BEGIN" => Tok::Begin,
                    "END" => Tok::End,
                    "TABLE" => Tok::Table,
                    "OF" => Tok::Of,
                    "APPEND" => Tok::Append,
                    "TO" => Tok::To,
                    "LOOP" => Tok::Loop,
                    "ENDLOOP" => Tok::Endloop,
                    "AT" => Tok::At,
                    "READ" => Tok::Read,
                    "INDEX" => Tok::Index,
                    "INTO" => Tok::Into,
                    "DESCRIBE" => Tok::Describe,
                    "LINES" => Tok::Lines,
                    "CLEAR" => Tok::Clear,
                    "TRY" => Tok::Try,
                    "CATCH" => Tok::Catch,
                    "ENDTRY" => Tok::Endtry,
                    "RAISE" => Tok::Raise,
                    "EXCEPTION" => Tok::Exception,
                    "AND" => Tok::And,
                    "OR" => Tok::Or,
                    _ => Tok::Ident(s),
                };
                out.push(Token {
                    kind,
                    line: sl,
                    col: sc,
                });
                // Tight `-` directly between an identifier and a following
                // identifier (no spaces) is the component selector, e.g.
                // `person-name` / `sy-index`. A `-` with spaces is subtraction.
                if self.peek() == Some('-')
                    && self
                        .chars
                        .get(self.pos + 1)
                        .copied()
                        .is_some_and(|after| after.is_alphabetic() || after == '_')
                {
                    let (dl, dc) = (self.line, self.col);
                    self.advance(); // consume '-'
                    out.push(Token {
                        kind: Tok::CompDash,
                        line: dl,
                        col: dc,
                    });
                }
                continue;
            }

            // String concatenation operator: &&
            if c == '&' {
                self.advance();
                if self.peek() == Some('&') {
                    self.advance();
                    out.push(Token {
                        kind: Tok::AmpAmp,
                        line: sl,
                        col: sc,
                    });
                    continue;
                }
                return Err(Diag::new(
                    "expected '&&' (single '&' is not an operator)",
                    sl,
                    sc,
                ));
            }

            // Two-char comparison operators: <, <=, <>, >, >=
            if c == '<' {
                self.advance();
                let kind = match self.peek() {
                    Some('=') => {
                        self.advance();
                        Tok::Le
                    }
                    Some('>') => {
                        self.advance();
                        Tok::Ne
                    }
                    _ => Tok::Lt,
                };
                out.push(Token {
                    kind,
                    line: sl,
                    col: sc,
                });
                continue;
            }
            if c == '>' {
                self.advance();
                let kind = match self.peek() {
                    Some('=') => {
                        self.advance();
                        Tok::Ge
                    }
                    _ => Tok::Gt,
                };
                out.push(Token {
                    kind,
                    line: sl,
                    col: sc,
                });
                continue;
            }

            // Single-char symbols
            self.advance();
            let kind = match c {
                '=' => Tok::Eq,
                '+' => Tok::Plus,
                '*' => Tok::Star,
                '/' => Tok::Slash,
                '(' => Tok::LParen,
                ')' => Tok::RParen,
                ',' => Tok::Comma,
                '.' => Tok::Dot,
                '-' => Tok::Minus,
                other => return Err(Diag::new(format!("unexpected character: {:?}", other), sl, sc)),
            };
            out.push(Token {
                kind,
                line: sl,
                col: sc,
            });
        }
    }
}
