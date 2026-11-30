use crate::{Diagnostic, SyntaxToken, SyntaxTokenKind, TextSpan};

pub(crate) fn lex(path: &str, source: &str) -> (Vec<SyntaxToken>, Vec<Diagnostic>) {
    let mut lexer = Lexer {
        path,
        source,
        offset: 0,
        tokens: Vec::new(),
        diagnostics: Vec::new(),
    };
    lexer.run();
    (lexer.tokens, lexer.diagnostics)
}

struct Lexer<'a> {
    path: &'a str,
    source: &'a str,
    offset: usize,
    tokens: Vec<SyntaxToken>,
    diagnostics: Vec<Diagnostic>,
}

impl Lexer<'_> {
    fn run(&mut self) {
        while self.offset < self.source.len() {
            let start = self.offset;
            let character = self.current_char().expect("offset is in source");
            let kind = match character {
                ' ' | '\t' => {
                    self.consume_while(|item| matches!(item, ' ' | '\t'));
                    SyntaxTokenKind::Whitespace
                }
                '\n' => {
                    self.advance_char();
                    SyntaxTokenKind::Newline
                }
                '\r' => {
                    self.advance_char();
                    self.diagnostics.push(Diagnostic::error(
                        self.path,
                        self.source,
                        TextSpan::new(start, self.offset),
                        "MCL001",
                        "carriage returns are not allowed; use LF line endings",
                    ));
                    SyntaxTokenKind::Unknown
                }
                '/' if self.remaining().starts_with("//") => {
                    self.advance_char();
                    self.advance_char();
                    self.consume_while(|item| item != '\n');
                    SyntaxTokenKind::LineComment
                }
                '(' => self.single(SyntaxTokenKind::LeftParenthesis),
                ')' => self.single(SyntaxTokenKind::RightParenthesis),
                '{' => self.single(SyntaxTokenKind::LeftBrace),
                '}' => self.single(SyntaxTokenKind::RightBrace),
                ',' => self.single(SyntaxTokenKind::Comma),
                ':' => self.single(SyntaxTokenKind::Colon),
                '=' => self.single(SyntaxTokenKind::Equals),
                '/' => self.single(SyntaxTokenKind::Slash),
                '*' => self.single(SyntaxTokenKind::Star),
                '+' => self.single(SyntaxTokenKind::Plus),
                '%' => self.single(SyntaxTokenKind::Percent),
                '.' => self.single(SyntaxTokenKind::Dot),
                '-' if self.remaining().starts_with("->") => {
                    self.advance_char();
                    self.advance_char();
                    SyntaxTokenKind::Arrow
                }
                '-' => self.single(SyntaxTokenKind::Minus),
                '"' => self.string(),
                '0'..='9' => {
                    self.consume_while(|item| item.is_ascii_digit());
                    SyntaxTokenKind::Integer
                }
                character if is_identifier_start(character) => {
                    self.consume_while(is_identifier_continue);
                    SyntaxTokenKind::Identifier
                }
                _ => {
                    self.advance_char();
                    self.diagnostics.push(Diagnostic::error(
                        self.path,
                        self.source,
                        TextSpan::new(start, self.offset),
                        "MCL001",
                        format!("unsupported character {character:?}"),
                    ));
                    SyntaxTokenKind::Unknown
                }
            };
            self.push(kind, start, self.offset);
        }

        self.tokens.push(SyntaxToken {
            kind: SyntaxTokenKind::EndOfFile,
            text: String::new(),
            span: TextSpan::empty(self.source.len()),
        });
    }

    fn single(&mut self, kind: SyntaxTokenKind) -> SyntaxTokenKind {
        self.advance_char();
        kind
    }

    fn string(&mut self) -> SyntaxTokenKind {
        let start = self.offset;
        self.advance_char();
        let mut escaped = false;
        let mut terminated = false;

        while let Some(character) = self.current_char() {
            if character == '\n' {
                break;
            }
            self.advance_char();
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                terminated = true;
                break;
            }
        }

        if !terminated {
            self.diagnostics.push(Diagnostic::error(
                self.path,
                self.source,
                TextSpan::new(start, self.offset),
                "MCL002",
                "unterminated string literal",
            ));
        }
        SyntaxTokenKind::String
    }

    fn push(&mut self, kind: SyntaxTokenKind, start: usize, end: usize) {
        self.tokens.push(SyntaxToken {
            kind,
            text: self.source[start..end].to_owned(),
            span: TextSpan::new(start, end),
        });
    }

    fn current_char(&self) -> Option<char> {
        self.remaining().chars().next()
    }

    fn remaining(&self) -> &str {
        &self.source[self.offset..]
    }

    fn advance_char(&mut self) {
        if let Some(character) = self.current_char() {
            self.offset += character.len_utf8();
        }
    }

    fn consume_while(&mut self, predicate: impl Fn(char) -> bool) {
        while self.current_char().is_some_and(&predicate) {
            self.advance_char();
        }
    }
}

const fn is_identifier_start(character: char) -> bool {
    character.is_ascii_alphabetic() || character == '_'
}

const fn is_identifier_continue(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '-')
}

#[cfg(test)]
mod tests {
    use super::lex;
    use crate::SyntaxTokenKind;

    #[test]
    fn lexer_preserves_comments_and_trivia() {
        let source = "// human note\ntrack glass";
        let (tokens, diagnostics) = lex("score/main.mcore", source);

        assert!(diagnostics.is_empty());
        assert!(tokens.iter().any(|token| {
            token.kind == SyntaxTokenKind::LineComment && token.text == "// human note"
        }));
        let reconstructed: String = tokens
            .iter()
            .filter(|token| token.kind != SyntaxTokenKind::EndOfFile)
            .map(|token| token.text.as_str())
            .collect();
        assert_eq!(reconstructed, source);
    }
}
