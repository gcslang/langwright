//! Navigation over borrowed or owned parser inputs.
use std::ops::Deref;

/// An index into one stream. For raw streams trivia counts, while for
/// projected streams only significant tokens count. EOF is the slice end.
#[derive(Clone, Copy, Debug)]
pub struct Input<S> {
    items: S,
    at: usize,
}
impl<S, T> Input<S>
where
    S: Deref<Target = [T]>,
{
    /// Start before the first token. Do not append an EOF sentinel.
    pub fn new(items: S) -> Self {
        Self { items, at: 0 }
    }
    /// Save this position for progress checks, recovery or a production.
    pub fn position(&self) -> usize {
        self.at
    }
    /// Look ahead without consuming input. None denotes EOF.
    pub fn peek(&self, n: usize) -> Option<&T> {
        self.items[self.at..].get(n)
    }
    /// Look ahead while ignoring language-defined trivia.
    pub fn significant(&self, n: usize, skip: impl Fn(&T) -> bool) -> Option<&T> {
        self.items[self.at..].iter().filter(|t| !skip(t)).nth(n)
    }
    /// Consume one input, remaining at the end on repeated EOF reads.
    pub fn bump(&mut self) -> Option<&T> {
        let item = self.items.get(self.at)?;
        self.at += 1;
        Some(item)
    }
    /// Return to an earlier saved position in this stream.
    pub fn rewind(&mut self, position: usize) {
        assert!(position <= self.at, "cannot rewind forward");
        self.at = position;
    }
    /// Stop parsing without scanning the remaining tokens.
    pub fn exhaust(&mut self) {
        self.at = self.items.len()
    }
}
impl<S, K> Input<S>
where
    S: Deref<Target = [crate::Token<K>]>,
    K: Copy,
{
    /// Index and byte offset after a trivia prefix. Leaves the cursor intact
    /// so a direct builder can emit skipped tokens into the correct parent.
    pub fn after_trivia(&self, mut offset: u32, skip: impl Fn(K) -> bool) -> (usize, u32) {
        let mut index = self.at;
        while let Some(token) = self.items.get(index).filter(|token| skip(token.kind)) {
            index += 1;
            offset += token.len;
        }
        (index, offset)
    }
}

impl<S, T> Deref for Input<S>
where
    S: Deref<Target = [T]>,
{
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.items
    }
}

/// Choose once per parse. InputsOnly keeps semantic payloads and skips
/// storage for raw leaves, production events and the open marker stack.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Projection {
    /// Produce the lossless representation alongside compiler inputs.
    #[default]
    Lossless,
    /// Produce compiler inputs only.
    InputsOnly,
}

/// Language adapter for direct or deferred production boundaries.
/// The host handles trivia, source coordinates and recovery policy.
pub trait Production<K> {
    /// Direct builders can use unit. Rewindable parsers can use a journal marker.
    type Mark;
    /// Open one production at the current parser position.
    fn begin(&mut self, kind: K) -> Self::Mark;
    /// End a production, including on a returned error.
    fn end(&mut self, mark: Self::Mark);
}

/// Scope a fallible or infallible rule, preserving its exact return type.
/// Recovery of a failed scope belongs to its enclosing synchronization rule.
#[inline]
pub fn scoped<K, P: Production<K>, R>(
    parser: &mut P,
    kind: K,
    read: impl FnOnce(&mut P) -> R,
) -> R {
    let mark = parser.begin(kind);
    let answer = read(parser);
    parser.end(mark);
    answer
}
