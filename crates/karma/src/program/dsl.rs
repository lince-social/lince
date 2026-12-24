use std::fmt;

use serde::{Deserialize, Serialize};

mod format;
mod lexer;
mod parse;

use format::enum_atom;

pub use format::{format_frequency, format_program};
pub use parse::{parse_frequency, parse_program};

pub const MAX_DSL_BYTES: usize = 1_048_576;
pub const MAX_DSL_TOKENS: usize = 100_000;
pub const MAX_DSL_STRING_BYTES: usize = 65_536;
pub const MAX_DSL_NESTING: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DslErrorKind {
    SourceTooLarge,
    TooManyTokens,
    StringTooLarge,
    NestingTooDeep,
    UnexpectedCharacter,
    UnexpectedToken,
    UnexpectedEnd,
    InvalidAtom,
    DuplicateDeclaration,
    MissingDeclaration,
    TrailingInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KarmaDslError {
    pub kind: DslErrorKind,
    pub offset: usize,
    pub line: usize,
    pub column: usize,
    pub message: String,
}

impl fmt::Display for KarmaDslError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} at {}:{} (byte {}): {}",
            enum_atom(&self.kind),
            self.line,
            self.column,
            self.offset,
            self.message
        )
    }
}

impl std::error::Error for KarmaDslError {}

#[derive(Clone, Copy)]
struct Position {
    offset: usize,
    line: usize,
    column: usize,
}

impl Position {
    const START: Self = Self {
        offset: 0,
        line: 1,
        column: 1,
    };

    fn advance(&mut self, byte: u8) {
        self.offset += 1;
        if byte == b'\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
    }

    fn error(self, kind: DslErrorKind, message: impl Into<String>) -> KarmaDslError {
        KarmaDslError {
            kind,
            offset: self.offset,
            line: self.line,
            column: self.column,
            message: message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DslErrorKind, KarmaDslError, parse_program};

    #[test]
    fn lexical_errors_precede_grammar_errors_and_report_byte_columns() {
        assert_eq!(
            parse_program("wrong\n\"é\";界").unwrap_err(),
            KarmaDslError {
                kind: DslErrorKind::UnexpectedCharacter,
                offset: 11,
                line: 2,
                column: 6,
                message: "Unicode is allowed only inside string literals".into(),
            }
        );
    }
}
