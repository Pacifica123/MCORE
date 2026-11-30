use std::fmt;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextSpan {
    pub start: usize,
    pub end: usize,
}

impl TextSpan {
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    pub const fn empty(offset: usize) -> Self {
        Self {
            start: offset,
            end: offset,
        }
    }

    pub const fn cover(self, other: Self) -> Self {
        Self {
            start: self.start,
            end: other.end,
        }
    }

    pub const fn len(self) -> usize {
        self.end.saturating_sub(self.start)
    }

    pub const fn is_empty(self) -> bool {
        self.start == self.end
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SourcePosition {
    pub byte: usize,
    pub line: usize,
    pub column: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceRange {
    pub path: String,
    pub start: SourcePosition,
    pub end: SourcePosition,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiagnosticSeverity {
    Error,
    Warning,
}

impl fmt::Display for DiagnosticSeverity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Error => formatter.write_str("error"),
            Self::Warning => formatter.write_str("warning"),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Diagnostic {
    pub severity: DiagnosticSeverity,
    pub code: &'static str,
    pub message: String,
    pub range: SourceRange,
    source_line: Option<String>,
}

impl Diagnostic {
    pub fn error(
        path: impl Into<String>,
        source: &str,
        span: TextSpan,
        code: &'static str,
        message: impl Into<String>,
    ) -> Self {
        Self::new(DiagnosticSeverity::Error, path, source, span, code, message)
    }

    pub fn warning(
        path: impl Into<String>,
        source: &str,
        span: TextSpan,
        code: &'static str,
        message: impl Into<String>,
    ) -> Self {
        Self::new(
            DiagnosticSeverity::Warning,
            path,
            source,
            span,
            code,
            message,
        )
    }

    pub fn file_error(
        path: impl Into<String>,
        code: &'static str,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity: DiagnosticSeverity::Error,
            code,
            message: message.into(),
            range: SourceRange {
                path: path.into(),
                start: SourcePosition {
                    byte: 0,
                    line: 1,
                    column: 1,
                },
                end: SourcePosition {
                    byte: 0,
                    line: 1,
                    column: 1,
                },
            },
            source_line: None,
        }
    }

    fn new(
        severity: DiagnosticSeverity,
        path: impl Into<String>,
        source: &str,
        span: TextSpan,
        code: &'static str,
        message: impl Into<String>,
    ) -> Self {
        let start = span.start.min(source.len());
        let end = span.end.max(start).min(source.len());
        let start_position = source_position(source, start);
        let end_position = source_position(source, end);
        let line_start = source[..start]
            .rfind('\n')
            .map_or(0, |position| position + 1);
        let line_end = source[start..]
            .find('\n')
            .map_or(source.len(), |relative| start + relative);

        Self {
            severity,
            code,
            message: message.into(),
            range: SourceRange {
                path: path.into(),
                start: start_position,
                end: end_position,
            },
            source_line: Some(source[line_start..line_end].to_owned()),
        }
    }

    /// Stable machine-readable diagnostic; offsets are bytes, lines/columns one-based.
    pub fn to_json(&self) -> String {
        let start = self.range.start;
        let end = self.range.end;
        format!(
            r#"{{"severity":{},"code":{},"message":{},"range":{{"path":{},"start":{{"byte":{},"line":{},"column":{}}},"end":{{"byte":{},"line":{},"column":{}}}}}}}"#,
            json_string(&self.severity.to_string()),
            json_string(self.code),
            json_string(&self.message),
            json_string(&self.range.path),
            start.byte,
            start.line,
            start.column,
            end.byte,
            end.line,
            end.column,
        )
    }

    pub fn render(&self) -> String {
        let header = format!(
            "{}:{}:{}: {}[{}]: {}",
            self.range.path,
            self.range.start.line,
            self.range.start.column,
            self.severity,
            self.code,
            self.message
        );
        let Some(source_line) = &self.source_line else {
            return header;
        };

        let width = self.range.start.line.to_string().len();
        let underline_offset = self.range.start.column.saturating_sub(1);
        let same_line = self.range.start.line == self.range.end.line;
        let underline_len = if same_line {
            self.range
                .end
                .column
                .saturating_sub(self.range.start.column)
                .max(1)
        } else {
            1
        };

        format!(
            "{header}\n{:>width$} | {source_line}\n{:>width$} | {}{}",
            self.range.start.line,
            "",
            " ".repeat(underline_offset),
            "^".repeat(underline_len),
            width = width
        )
    }
}

fn json_string(value: &str) -> String {
    use std::fmt::Write;
    let mut result = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            ch if ch <= '\u{001f}' => {
                let _ = write!(result, "\\u{:04x}", u32::from(ch));
            }
            ch => result.push(ch),
        }
    }
    result.push('"');
    result
}

fn source_position(source: &str, byte: usize) -> SourcePosition {
    let prefix = &source[..floor_char_boundary(source, byte)];
    let line = prefix.bytes().filter(|byte| *byte == b'\n').count() + 1;
    let column = prefix.rsplit_once('\n').map_or_else(
        || prefix.chars().count() + 1,
        |(_, tail)| tail.chars().count() + 1,
    );

    SourcePosition { byte, line, column }
}

fn floor_char_boundary(source: &str, mut byte: usize) -> usize {
    byte = byte.min(source.len());
    while !source.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

#[cfg(test)]
mod tests {
    use super::{Diagnostic, TextSpan};

    #[test]
    fn diagnostic_keeps_byte_and_human_positions() {
        let source = "// пример\ntrack";
        let start = source.find("track").expect("text exists");
        let diagnostic = Diagnostic::error(
            "score/main.mcore",
            source,
            TextSpan::new(start, start + 5),
            "MCL100",
            "test",
        );

        assert_eq!(diagnostic.range.start.byte, start);
        assert_eq!(diagnostic.range.start.line, 2);
        assert_eq!(diagnostic.range.start.column, 1);
        assert!(diagnostic.render().contains("2 | track"));
    }
}
