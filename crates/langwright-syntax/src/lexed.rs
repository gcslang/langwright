//! Two views of a single lexical pass.
use crate::{Projection, Token};
use std::ops::Range;

/// Build raw tokens and significant parser inputs together. A parser input
/// may borrow source text or contain a decoded literal. Trivia needs no
/// semantic placeholder. The index in the parser inputs is also the
/// significant coordinate used by [crate::Journal].
pub struct Lexed<'s, K, T> {
    text: &'s str,
    start: u32,
    projection: Projection,
    raw: Vec<(Token<K>, bool)>,
    inputs: Vec<T>,
}

impl<'s, K, T> Lexed<'s, K, T> {
    /// Reject text outside the Rowan address space before allocation.
    pub fn new(text: &'s str) -> Option<Self> {
        Self::with_projection(text, Projection::Lossless)
    }

    /// Select whether to retain raw tokens. Both modes validate boundaries.
    pub fn with_projection(text: &'s str, projection: Projection) -> Option<Self> {
        u32::try_from(text.len()).ok()?;
        Some(Self {
            text,
            projection,
            start: 0,
            raw: Vec::new(),
            inputs: Vec::new(),
        })
    }

    /// Record a significant token and construct its parser input from
    /// its original spelling and byte range.
    pub fn token(&mut self, kind: K, end: usize, make: impl FnOnce(&'s str, Range<u32>) -> T) {
        let start = self.start;
        self.advance(kind, end, false);
        self.inputs
            .push(make(&self.text[start as usize..end], start..self.start));
    }

    /// Record bytes skipped by the parser.
    pub fn trivia(&mut self, kind: K, end: usize) {
        self.advance(kind, end, true)
    }

    fn advance(&mut self, kind: K, end: usize, trivia: bool) {
        assert!(
            end > self.start as usize && self.text.is_char_boundary(end),
            "invalid lexer boundary"
        );
        let len = end as u32 - self.start;
        if self.projection == Projection::Lossless {
            self.raw.push((Token { kind, len }, trivia));
        }
        self.start = end as u32;
    }

    /// Reserved raw token slots, excluding semantic inputs.
    pub fn raw_capacity(&self) -> usize {
        self.raw.capacity()
    }

    /// Return semantic inputs and their journal. The journal owns the original
    /// source reference and any retained leaves, including for empty files.
    /// Panics if the lexer left any source bytes unaccounted for.
    pub fn finish(self) -> (Vec<T>, crate::Journal<'s, K>) {
        assert_eq!(self.start as usize, self.text.len(), "unscanned suffix");
        (
            self.inputs,
            crate::Journal::from_lexer(self.text, self.projection, self.raw),
        )
    }
}
