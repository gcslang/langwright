//! LSP adapters. Each language owns its request handlers and publication policy.
use lsp_types::{Position, PositionEncodingKind, Range, TextDocumentContentChangeEvent};
use std::cell::Cell;
use text_size::TextRange;
mod queue;
pub use queue::SerialQueue;
#[derive(Clone, Copy)]
/// Negotiated LSP character units.
pub enum Encoding {
    /// Bytes.
    Utf8,
    /// UTF-16 code units.
    Utf16,
}

impl Encoding {
    /// Advertised position encoding.
    pub fn kind(self) -> PositionEncodingKind {
        match self {
            Self::Utf8 => PositionEncodingKind::UTF8,
            Self::Utf16 => PositionEncodingKind::UTF16,
        }
    }
}

/// Position conversions for one immutable text.
pub struct Lines<'a> {
    text: &'a str,
    index: LineIndex,
    utf16: Cell<Column>,
}

/// The last boundary converted by this request, never shared across edits.
#[derive(Clone, Copy, Default)]
struct Column {
    start: usize,
    bytes: usize,
    units: usize,
}

pub use langwright_source::LineIndex;
/// Attach the index to the text it was built for.
pub trait IndexedLines {
    /// Use only with the matching source text.
    fn lines<'a>(&self, text: &'a str) -> Lines<'a>;
}
impl IndexedLines for LineIndex {
    fn lines<'a>(&self, text: &'a str) -> Lines<'a> {
        Lines {
            text,
            index: self.clone(),
            utf16: Cell::default(),
        }
    }
}
impl<'a> Lines<'a> {
    /// Index a fresh buffer.
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            index: LineIndex::new(text),
            utf16: Cell::default(),
        }
    }

    /// Clamp columns past line end and reject split code points.
    pub fn offset(&self, position: Position, encoding: Encoding) -> Option<usize> {
        let starts = self.index.starts();
        let start = *starts.get(position.line as usize)?;
        let end = starts
            .get(position.line as usize + 1)
            .copied()
            .unwrap_or(self.text.len());
        let line = self.text[start..end].trim_end_matches(['\r', '\n']);
        let column = position.character as usize;
        match encoding {
            Encoding::Utf8 => {
                let offset = column.min(line.len());
                line.is_char_boundary(offset).then_some(start + offset)
            }
            Encoding::Utf16 => {
                let prefix = &line.as_bytes()[..column.min(line.len())];
                if prefix.is_ascii() {
                    return Some(start + prefix.len());
                }
                let mut units = 0;
                for (offset, character) in line.char_indices() {
                    if units == column {
                        return Some(start + offset);
                    }
                    units += character.len_utf16();
                    if units > column {
                        return None;
                    }
                }
                Some(start + line.len())
            }
        }
    }

    /// Keep rows on the requested lines from a slice sorted by byte offset.
    /// The caller still checks the first and last columns in its encoding.
    pub fn on_lines<'b, T>(
        &self,
        rows: &'b [T],
        range: Range,
        offset: impl Fn(&T) -> usize,
    ) -> &'b [T] {
        let starts = self.index.starts();
        let Some(&start) = starts.get(range.start.line as usize) else {
            return &[];
        };
        let rows = if start == 0 {
            rows
        } else {
            &rows[rows.partition_point(|row| offset(row) < start)..]
        };
        let after = range
            .end
            .line
            .checked_add(1)
            .and_then(|line| starts.get(line as usize));
        match after {
            Some(&end) => &rows[..rows.partition_point(|row| offset(row) < end)],
            None => rows,
        }
    }

    /// Tokens usually continue on the same line or the one just after
    /// it. Use that locality without walking over long gaps or assuming
    /// that a recovered or overlapping span must move forward.
    pub fn ordered_ranges(&self, encoding: Encoding) -> impl FnMut(TextRange) -> Range + '_ {
        let starts = self.index.starts();
        let mut line = 0;
        let mut position = move |offset: usize| {
            let offset = self.text.floor_char_boundary(offset);
            if starts.get(line + 1).is_some_and(|&next| next <= offset) {
                line += 1;
            }
            if starts[line] > offset || starts.get(line + 1).is_some_and(|&next| next <= offset) {
                line = starts.partition_point(|&start| start <= offset) - 1;
            }
            self.position_on_line(line, offset, encoding)
        };
        move |range| {
            Range::new(
                position(usize::from(range.start())),
                position(usize::from(range.end())),
            )
        }
    }

    /// Convert a byte offset to a protocol position.
    pub fn position(&self, offset: usize, encoding: Encoding) -> Position {
        let offset = self.text.floor_char_boundary(offset);
        let starts = self.index.starts();
        let line = starts.partition_point(|&start| start <= offset) - 1;
        self.position_on_line(line, offset, encoding)
    }

    fn position_on_line(&self, line: usize, offset: usize, encoding: Encoding) -> Position {
        let starts = self.index.starts();
        let prefix = self.text[starts[line]..offset].trim_end_matches(['\r', '\n']);
        let column = match encoding {
            Encoding::Utf8 => prefix.len(),
            Encoding::Utf16 => self.utf16_column(starts[line], prefix),
        };
        Position::new(line as u32, column as u32)
    }

    // Tokens and highlights usually arrive in order. On a long line,
    // count only the characters since the previous boundary. For a jump
    // backwards, use whichever boundary is closer.
    fn utf16_column(&self, start: usize, prefix: &str) -> usize {
        let last = self.utf16.get();
        let bytes = prefix.len();
        let units = if last.start != start {
            prefix.encode_utf16().count()
        } else if bytes >= last.bytes {
            last.units + prefix[last.bytes..].encode_utf16().count()
        } else if last.bytes - bytes < bytes {
            last.units
                - self.text[start + bytes..start + last.bytes]
                    .encode_utf16()
                    .count()
        } else {
            prefix.encode_utf16().count()
        };
        self.utf16.set(Column {
            start,
            bytes,
            units,
        });
        units
    }

    /// Convert both boundaries.
    pub fn range(&self, range: TextRange, encoding: Encoding) -> Range {
        Range::new(
            self.position(u32::from(range.start()) as usize, encoding),
            self.position(u32::from(range.end()) as usize, encoding),
        )
    }
}

/// Stage one notification in order. A bad boundary rejects the entire batch.
/// The optional cached index must describe the original text.
pub fn changed(
    original: &str,
    index: Option<&LineIndex>,
    changes: Vec<TextDocumentContentChangeEvent>,
    encoding: Encoding,
) -> Option<(String, Option<LineIndex>)> {
    let mut text = std::borrow::Cow::Borrowed(original);
    let mut index = index.cloned();
    for change in changes {
        if let Some(range) = change.range {
            let current = index.get_or_insert_with(|| LineIndex::new(&text));
            let (start, end) = {
                let lines = current.lines(&text);
                (
                    lines.offset(range.start, encoding)?,
                    lines.offset(range.end, encoding)?,
                )
            };
            if start > end {
                return None;
            }
            current.replace(&mut text, start..end, &change.text);
        } else {
            text = std::borrow::Cow::Owned(change.text);
            index = None;
        }
    }
    Some((text.into_owned(), index))
}
