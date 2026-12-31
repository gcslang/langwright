//! Lossless syntax support. Languages choose their kinds, trivia and recovery policy.
pub use rowan;
use rowan::{Checkpoint, GreenNode, GreenNodeBuilder, SyntaxKind};

/// One contiguous piece of source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token<K> {
    /// Language-defined classification.
    pub kind: K,
    /// Original byte length.
    pub len: u32,
}

/// A cheap lookahead position over a token stream covering at most u32::MAX bytes.
#[derive(Clone, Copy)]
pub struct Cursor<'a, K> {
    /// Complete stream, including trivia.
    pub tokens: &'a [Token<K>],
    /// Next raw token or stream length.
    pub index: usize,
    /// Byte offset of that token.
    pub offset: u32,
}

impl<K: Copy> Cursor<'_, K> {
    /// Raw index and byte offset after skipping a prefix.
    pub fn skip(mut self, trivia: impl Fn(K) -> bool) -> (usize, u32) {
        while let Some(t) = self.tokens.get(self.index).filter(|t| trivia(t.kind)) {
            self.offset += t.len;
            self.index += 1;
        }
        (self.index, self.offset)
    }
    /// Zero-based significant lookahead. The language supplies its EOF policy.
    pub fn nth(self, n: usize, trivia: impl Fn(K) -> bool) -> Option<K> {
        self.tokens[self.index..]
            .iter()
            .filter(|t| !trivia(t.kind))
            .nth(n)
            .map(|t| t.kind)
    }
}

/// Build a single balanced Rowan root. Tokens consume consecutive source
/// slices, so recovery cannot silently replace text or omit a suffix.
pub struct Builder<'a> {
    text: &'a str,
    inner: GreenNodeBuilder<'static>,
}
impl<'a> Builder<'a> {
    /// Start with the complete source.
    pub fn new(text: &'a str) -> Self {
        assert!(u32::try_from(text.len()).is_ok());
        Self {
            text,
            inner: GreenNodeBuilder::new(),
        }
    }
    /// Begin a node.
    pub fn start_node(&mut self, k: SyntaxKind) {
        self.inner.start_node(k)
    }
    /// Save a boundary for wrapping already parsed children.
    pub fn checkpoint(&self) -> Checkpoint {
        self.inner.checkpoint()
    }
    /// Begin a node at a preceding boundary in this parent.
    pub fn start_node_at(&mut self, c: Checkpoint, k: SyntaxKind) {
        self.inner.start_node_at(c, k)
    }
    /// Consume exactly this many bytes. Panics on a broken lexer boundary.
    pub fn token(&mut self, k: SyntaxKind, len: u32) {
        let (token, remaining) = self.text.split_at(len as usize);
        self.inner.token(k, token);
        self.text = remaining;
    }
    /// Close the innermost node.
    pub fn finish_node(&mut self) {
        self.inner.finish_node()
    }
    /// Return the tree. Panics for unconsumed text or an unbalanced tree.
    pub fn finish(self) -> GreenNode {
        assert!(self.text.is_empty(), "unconsumed syntax input");
        self.inner.finish()
    }
}

use std::sync::{Arc, OnceLock};

/// A single immutable parse input shared across independently scheduled
/// readers. Capture every dialect/configuration input in the initializer.
pub struct Resident<T> {
    text: Arc<str>,
    parse: Box<dyn Fn(&str) -> T + Send + Sync>,
    value: OnceLock<T>,
}

impl<T> Resident<T> {
    /// Construct a lazy input. The initializer must not recursively read this slot.
    pub fn new(text: Arc<str>, parse: impl Fn(&str) -> T + Send + Sync + 'static) -> Self {
        Self {
            text,
            parse: Box::new(parse),
            value: OnceLock::new(),
        }
    }
    /// Exact bytes on which the value depends.
    pub fn text(&self) -> &Arc<str> {
        &self.text
    }
    /// Share the first successful initialization with all readers.
    pub fn get(&self) -> &T {
        self.value.get_or_init(|| (self.parse)(&self.text))
    }
}
mod generate;
