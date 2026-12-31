use std::{borrow::Cow, ops::Range as Bytes, sync::Arc};

/// Line starts shared by requests on the same immutable document.
#[derive(Clone)]
pub struct LineIndex(Arc<Vec<usize>>);

impl LineIndex {
    /// Index CR, LF and CRLF boundaries.
    pub fn new(text: &str) -> Self {
        let mut starts = vec![0];
        Self::scan(&mut starts, 0, text);
        Self(Arc::new(starts))
    }

    /// Byte offsets of all line starts, including the initial zero.
    pub fn starts(&self) -> &[usize] {
        &self.0
    }

    fn scan(starts: &mut Vec<usize>, base: usize, text: &str) {
        let mut bytes = text.bytes().enumerate().peekable();
        while let Some((offset, byte)) = bytes.next() {
            match byte {
                b'\r' if bytes.peek().is_some_and(|&(_, next)| next == b'\n') => {
                    bytes.next();
                    starts.push(base + offset + 2);
                }
                b'\r' | b'\n' => starts.push(base + offset + 1),
                _ => {}
            }
        }
    }

    /// The next edit's coordinates refer to the text after this edit.
    /// When line breaks can change, rescan the touched lines, including
    /// the previous line since a new LF can turn a preceding CR into CRLF.
    /// The text must match this index and the range must be a valid UTF-8 slice.
    pub fn replace(&mut self, text: &mut Cow<'_, str>, range: Bytes<usize>, replacement: &str) {
        let shift = |old: usize| old - range.len() + replacement.len();
        // Without a line break or a possible CRLF join, only the byte
        // offsets of later lines can change.
        let plain = !replacement.contains(['\r', '\n'])
            && !text[range.clone()].contains(['\r', '\n'])
            && !text[..range.start].ends_with('\r');
        match text {
            Cow::Owned(buffer) => buffer.replace_range(range.clone(), replacement),
            // First edit in the batch. Copy only the retained parts,
            // straight into a buffer large enough for this insertion.
            Cow::Borrowed(old) => {
                let mut buffer = String::with_capacity(shift(old.len()));
                buffer.push_str(&old[..range.start]);
                buffer.push_str(replacement);
                buffer.push_str(&old[range.end..]);
                *text = Cow::Owned(buffer);
            }
        }
        if plain {
            if range.len() == replacement.len() {
                return;
            }
            let after = self.0.partition_point(|&pos| pos <= range.end);
            if after < self.0.len() {
                for offset in &mut Arc::make_mut(&mut self.0)[after..] {
                    *offset = shift(*offset);
                }
            }
            return;
        }
        let starts = Arc::make_mut(&mut self.0);
        let first = starts
            .partition_point(|&pos| pos <= range.start)
            .saturating_sub(2);
        let after = starts.partition_point(|&pos| pos <= range.end);
        let start = starts[first];
        let end = starts.get(after).copied().map_or(text.len(), shift);
        let mut new = Vec::new();
        Self::scan(&mut new, start, &text[start..end]);
        // The scan includes the newline before the first untouched line.
        let resume = (after + 1).min(starts.len());
        if range.len() != replacement.len() {
            for offset in &mut starts[resume..] {
                *offset = shift(*offset);
            }
        }
        starts.splice(first + 1..resume, new);
    }
}

use super::{Encoding, Position, Source};

impl LineIndex {
    fn line(&self, row: usize, text: &str) -> Option<Bytes<usize>> {
        let start = *self.0.get(row)?;
        let end = self.0.get(row + 1).copied().unwrap_or(text.len());
        let content = text[start..end].trim_end_matches(['\r', '\n']);
        Some(start..start + content.len())
    }
}

impl Source {
    /// Convert a byte boundary to a strict position. The interior of a
    /// CRLF pair has no editor position.
    pub fn position(&self, offset: u64, encoding: Encoding) -> Option<Position> {
        let at = usize::try_from(offset).ok()?;
        if !self.text.is_char_boundary(at) {
            return None;
        }
        let index = self.index();
        let row = index.0.partition_point(|&start| start <= at) - 1;
        let line = index.line(row, &self.text)?;
        if at > line.end {
            return None;
        }
        let prefix = &self.text[line.start..at];
        let column = match encoding {
            Encoding::Utf8 => prefix.len(),
            Encoding::Utf16 => prefix.encode_utf16().count(),
        };
        Some(Position {
            line: row as u64,
            column: column as u64,
        })
    }

    /// Convert a position to a byte offset. Reject columns past the end
    /// of the line or inside a Unicode scalar, including surrogate pairs.
    pub fn offset(&self, pos: Position, encoding: Encoding) -> Option<u64> {
        let line = self
            .index()
            .line(usize::try_from(pos.line).ok()?, &self.text)?;
        let text = &self.text[line.clone()];
        let column = usize::try_from(pos.column).ok()?;
        let at = match encoding {
            Encoding::Utf8 => text.is_char_boundary(column).then_some(column)?,
            Encoding::Utf16 => {
                let mut units = 0;
                let mut bytes = 0;
                for c in text.chars() {
                    if units >= column {
                        break;
                    }
                    units += c.len_utf16();
                    bytes += c.len_utf8();
                }
                (units == column).then_some(bytes)?
            }
        };
        Some((line.start + at) as u64)
    }
}
