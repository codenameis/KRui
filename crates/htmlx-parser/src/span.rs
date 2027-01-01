//! Byte-offset to 1-based line / UTF-16 column span mapping for `.htmlx` templates.

/// Source span matching VS Code's 1-based line and 1-based UTF-16 code-unit columns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SourceSpan {
    pub start_byte: usize,
    pub end_byte: usize,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

impl SourceSpan {
    /// Returns an empty synthetic span anchored at `1:1`.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            start_byte: 0,
            end_byte: 0,
            line: 1,
            column: 1,
            end_line: 1,
            end_column: 1,
        }
    }

    /// Returns `true` when this span covers the 1-based `(line, column)` UTF-16 point.
    #[must_use]
    pub fn contains_line_col(&self, line: u32, column: u32) -> bool {
        if self.line == 0 || self.end_line == 0 {
            return false;
        }
        let after_start = line > self.line || (line == self.line && column >= self.column);
        let before_end =
            line < self.end_line || (line == self.end_line && column <= self.end_column);
        after_start && before_end
    }
}

/// Syntax or validation error produced while parsing an `.htmlx` template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HtmlxError {
    pub span: SourceSpan,
    pub message: String,
}

impl HtmlxError {
    #[must_use]
    pub fn new(span: SourceSpan, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for HtmlxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}:{}: {}",
            self.span.line, self.span.column, self.message
        )
    }
}

impl std::error::Error for HtmlxError {}

/// Precomputed line-start table converting UTF-8 byte offsets into UTF-16 `(line, col)` pairs.
pub struct LineIndex<'a> {
    src: &'a str,
    line_starts: Vec<usize>,
}

impl<'a> LineIndex<'a> {
    #[must_use]
    pub fn new(src: &'a str) -> Self {
        let mut line_starts = vec![0_usize];
        for (idx, b) in src.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(idx + 1);
            }
        }
        Self { src, line_starts }
    }

    /// Converts a UTF-8 byte offset (clamped to valid char boundaries) into 1-based `(line, utf16_col)`.
    #[must_use]
    pub fn line_col_utf16(&self, byte_offset: usize) -> (u32, u32) {
        let mut clamped = byte_offset.min(self.src.len());
        while clamped > 0 && !self.src.is_char_boundary(clamped) {
            clamped -= 1;
        }
        let line_idx = match self.line_starts.binary_search(&clamped) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let line_start = self.line_starts.get(line_idx).copied().unwrap_or(0);
        let slice = self.src.get(line_start..clamped).unwrap_or("");
        let utf16_col = slice.encode_utf16().count();
        let line = u32::try_from(line_idx.saturating_add(1)).unwrap_or(u32::MAX);
        let col = u32::try_from(utf16_col.saturating_add(1)).unwrap_or(u32::MAX);
        (line, col)
    }

    /// Builds a [`SourceSpan`] covering `start_byte..end_byte`.
    #[must_use]
    pub fn span(&self, start_byte: usize, end_byte: usize) -> SourceSpan {
        let lo = self.src.floor_char_boundary(start_byte.min(self.src.len()));
        let hi = self
            .src
            .ceil_char_boundary(end_byte.max(lo).min(self.src.len()));
        let (line, column) = self.line_col_utf16(lo);
        let (end_line, end_column) = self.line_col_utf16(hi);
        SourceSpan {
            start_byte: lo,
            end_byte: hi,
            line,
            column,
            end_line,
            end_column,
        }
    }
}
