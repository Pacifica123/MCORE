//! Tolerant lexical services over the actual DSL lexer and L0 catalog.
//! The parser expands patterns/constants, so this index retains their source names.
use crate::{SyntaxToken, SyntaxTokenKind as K, TextSpan, contract::ENTRIES, lexer::lex};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Symbol {
    pub name: String,
    pub kind: String,
    pub span: TextSpan,
    pub scope: TextSpan,
    pub global: bool,
}

#[derive(Clone, Debug)]
pub struct SourceIndex {
    pub tokens: Vec<SyntaxToken>,
    pub symbols: Vec<Symbol>,
    pub folds: Vec<TextSpan>,
}

pub fn catalog() -> impl Iterator<Item = (&'static str, &'static str)> {
    ENTRIES.iter().copied()
}

pub fn documentation(name: &str) -> Option<&'static str> {
    ENTRIES
        .iter()
        .find(|entry| entry.0 == name)
        .map(|entry| entry.1)
}

pub fn index(path: &str, source: &str) -> SourceIndex {
    let (tokens, _) = lex(path, source);
    let significant: Vec<_> = tokens
        .iter()
        .filter(|t| !t.kind.is_trivia() && t.kind != K::EndOfFile)
        .collect();
    let mut stack = Vec::new();
    let mut folds = Vec::new();
    for t in &significant {
        match t.kind {
            K::LeftBrace => stack.push(t.span.start),
            K::RightBrace => {
                if let Some(start) = stack.pop() {
                    folds.push(TextSpan::new(start, t.span.end));
                }
            }
            _ => {}
        }
    }
    for start in stack {
        folds.push(TextSpan::new(start, source.len()));
    }
    let mut symbols = Vec::new();
    for (i, pair) in significant.windows(2).enumerate() {
        let [keyword, name] = pair else {
            continue;
        };
        if keyword.kind != K::Identifier || name.kind != K::Identifier {
            continue;
        }
        if !matches!(
            keyword.text.as_str(),
            "audio"
                | "tuning"
                | "clock"
                | "instrument"
                | "bus"
                | "send"
                | "automation"
                | "track"
                | "arrangement"
                | "const"
                | "pattern"
                | "curve"
                | "let"
                | "event"
                | "for"
                | "section"
        ) {
            continue;
        }
        // Do not confuse a parameter label with a declaration.
        if i > 0 && significant[i - 1].kind == K::Dot {
            continue;
        }
        let parent = folds
            .iter()
            .filter(|f| f.start < keyword.span.start && f.end >= keyword.span.end)
            .min_by_key(|f| f.len())
            .copied();
        let body = significant[i + 2..]
            .iter()
            .find(|t| matches!(t.kind, K::LeftBrace | K::Equals | K::RightBrace))
            .filter(|t| t.kind == K::LeftBrace)
            .and_then(|t| folds.iter().find(|f| f.start == t.span.start))
            .copied();
        let scope = if keyword.text == "for" {
            body.or(parent)
        } else {
            parent
        };
        symbols.push(Symbol {
            name: name.text.clone(),
            kind: keyword.text.clone(),
            span: name.span,
            scope: scope.unwrap_or(TextSpan::new(0, source.len())),
            global: scope.is_none(),
        });
        if keyword.text == "pattern" {
            if let Some(body) = body {
                for t in significant[i + 2..]
                    .iter()
                    .take_while(|t| t.span.start < body.start)
                {
                    if t.kind == K::Identifier {
                        symbols.push(Symbol {
                            name: t.text.clone(),
                            kind: "parameter".into(),
                            span: t.span,
                            scope: body,
                            global: false,
                        });
                    }
                }
            }
        }
    }
    SourceIndex {
        tokens,
        symbols,
        folds,
    }
}

impl SourceIndex {
    pub fn visible(&self, cursor: usize) -> impl Iterator<Item = &Symbol> {
        self.symbols.iter().filter(move |s| {
            (s.global || (s.scope.start <= cursor && cursor <= s.scope.end))
                && (s.span.start <= cursor
                    || (s.global && !matches!(s.kind.as_str(), "const" | "pattern" | "curve")))
        })
    }
}

/// Identifier or dotted builtin surrounding a byte cursor. UTF-8 safe.
pub fn word(source: &str, cursor: usize) -> TextSpan {
    let mut cursor = cursor.min(source.len());
    while !source.is_char_boundary(cursor) {
        cursor -= 1;
    }
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
    let start = source[..cursor]
        .char_indices()
        .rev()
        .find(|(_, c)| !allowed(*c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let end = source[cursor..]
        .char_indices()
        .find(|(_, c)| !allowed(*c))
        .map_or(source.len(), |(i, _)| cursor + i);
    TextSpan::new(start, end)
}

/// Innermost call and zero-based argument. Lexer excludes strings/comments from delimiter logic.
pub fn calls(source: &str, cursor: usize) -> Vec<(String, usize)> {
    let (tokens, _) = lex("", source);
    calls_with_tokens(source, cursor, &tokens)
}

pub fn calls_with_tokens(
    source: &str,
    cursor: usize,
    tokens: &[SyntaxToken],
) -> Vec<(String, usize)> {
    let mut stack = Vec::new();
    for t in tokens.iter().filter(|t| t.span.start < cursor) {
        match t.kind {
            K::LeftParenthesis => {
                let prefix = source[..t.span.start].trim_end();
                let span = word(prefix, prefix.len());
                stack.push((prefix[span.start..span.end].to_owned(), 0));
            }
            K::RightParenthesis => {
                stack.pop();
            }
            K::Comma => {
                if let Some((_, argument)) = stack.last_mut() {
                    *argument += 1;
                }
            }
            _ => {}
        }
    }
    stack
}

pub fn complete(prefix: &str, in_graph: bool) -> Vec<&'static str> {
    catalog()
        .filter(|(name, info)| {
            name.starts_with(prefix) && in_graph == info.contains("\"returns\":\"graph node\"")
        })
        .map(|(name, _)| name)
        .collect()
}

pub fn char_to_byte(source: &str, index: usize) -> usize {
    source
        .char_indices()
        .nth(index)
        .map_or(source.len(), |(byte, _)| byte)
}
pub fn byte_to_char(source: &str, byte: usize) -> usize {
    source.char_indices().take_while(|(i, _)| *i < byte).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_and_incomplete_graph() {
        let source = "// пример\ninstrument g = builtin.graph(pitch(), reson";
        assert_eq!(
            word(source, source.len()),
            TextSpan::new(source.len() - 5, source.len())
        );
        assert_eq!(
            calls(source, source.len()),
            vec![("builtin.graph".into(), 1)]
        );
        assert_eq!(complete("reson", true), vec!["resonator"]);
        assert!(complete("reson", false).is_empty());
        assert_eq!(
            char_to_byte(source, byte_to_char(source, source.len())),
            source.len()
        );
    }
    #[test]
    fn local_symbols_do_not_escape_blocks() {
        let source = "pattern p(a) { note(a, duration: 1) }\ntrack t { let cell = p(1) }\n";
        let idx = index("", source);
        assert!(
            idx.visible(source.find("note").unwrap())
                .any(|s| s.name == "a")
        );
        assert!(
            !idx.visible(source.len())
                .any(|s| s.name == "a" || s.name == "cell")
        );
    }
}
