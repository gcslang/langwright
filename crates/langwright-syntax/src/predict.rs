//! Runtime for Rust emitted by langwright-grammar. The grammar is compiled
//! into functions. This module owns cursor movement, trivia and recovery.
use crate::{
    Builder, Input, Production, Token,
    precedence::{self, Binding, InfixParser},
    scoped,
};
use rowan::{Checkpoint, GreenNode, Language};
use std::{cell::Cell, ops::Range};

/// A physical token covering its exact window-relative bytes, or a virtual
/// terminal at an empty range. Equal anchors retain caller order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lexeme<K> {
    /// Terminal kind. The grammar's SPACE kind denotes trivia.
    pub kind: K,
    /// UTF-8 boundaries relative to the supplied slice.
    pub bytes: Range<u32>,
}

/// Entry failure. Recoverable syntax errors remain on successful trees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// Window exceeds the syntax address space.
    TooLarge,
    /// Bad token index, including the end index for missing coverage.
    InvalidToken(usize),
    /// The caller requested cancellation. No partial tree is returned.
    Cancelled,
}

/// Semantic category, independent of diagnostic wording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum IssueKind {
    /// Required syntax was absent.
    Missing,
    /// Recovery skipped unexpected input.
    Unexpected,
    /// Input remained after a complete entry.
    Trailing,
    /// Active nesting limit reached.
    NestingLimit,
    /// Infix chain or operator depth limit reached.
    ExpressionLimit,
    /// A repeated rule failed to advance.
    NoProgress,
}
impl IssueKind {
    /// Whether parsing stopped and drained the remaining window.
    pub fn stopped(self) -> bool {
        !matches!(self, Self::Missing | Self::Unexpected)
    }
    fn message(self) -> &'static str {
        match self {
            Self::Missing => "expected syntax",
            Self::Unexpected => "unexpected input",
            Self::Trailing => "unexpected trailing input",
            Self::NestingLimit => "nesting limit exceeded",
            Self::ExpressionLimit => "expression limit exceeded",
            Self::NoProgress => "rule made no progress",
        }
    }
}

/// Unique expected terminals. Equality ignores presentation order.
#[derive(Clone)]
pub struct Expected<K>(Vec<K>);
impl<K: std::fmt::Debug> std::fmt::Debug for Expected<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl<K> std::ops::Deref for Expected<K> {
    type Target = [K];
    fn deref(&self) -> &[K] {
        &self.0
    }
}
impl<K: Eq> Expected<K> {
    /// Compare without relying on generated kind order or duplicate entries.
    pub fn matches(&self, other: &[K]) -> bool {
        self.iter().all(|k| other.contains(k)) && other.iter().all(|k| self.contains(k))
    }
}
impl<K: Eq> PartialEq for Expected<K> {
    fn eq(&self, other: &Self) -> bool {
        self.matches(other)
    }
}
impl<K: Eq> Eq for Expected<K> {}

/// A source-relative syntax error. Expected kinds stay available to editors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue<K: Eq> {
    /// Machine-readable reason.
    pub kind: IssueKind,
    /// Innermost production kind.
    pub rule: K,
    /// Enclosing named field, if present.
    pub field: Option<K>,
    /// Insert before the unexpected token or at the window end.
    pub insertion: Option<u32>,
    /// Unexpected token, or empty range at EOF.
    pub bytes: Range<u32>,
    /// Alternatives in deterministic order.
    pub expected: Expected<K>,
    /// Reason for this report.
    pub message: &'static str,
}

/// Classification supplied by the generated language.
pub trait Grammar: Language {
    /// Whitespace kind.
    const SPACE: Self::Kind;
    /// Invalid input or skipped subtree.
    const ERROR: Self::Kind;
    /// End sentinel, never emitted.
    const EOF: Self::Kind;
    /// Maximum live rule, field and infix nesting. The parser caps this
    /// at 128 even when a handwritten implementation requests more.
    const NESTING_LIMIT: usize = 64;
    /// Consume one nonempty prefix.
    fn scan(text: &str) -> Token<Self::Kind>;
    /// Generated grammars check cancellation within long tokens too.
    fn scan_checked(text: &str, _cancel: &dyn Fn() -> bool) -> Option<Token<Self::Kind>> {
        Some(Self::scan(text))
    }
    /// Generated grammars additionally reject nonterminal kinds.
    fn terminal(k: Self::Kind) -> bool {
        k != Self::EOF
    }
}

/// One parse of an immutable UTF-8 input.
pub struct Parser<'s, L: Grammar> {
    out: Builder<'s>,
    input: Input<Vec<Token<L::Kind>>>,
    offset: u32,
    rule: L::Kind,
    field: Option<L::Kind>,
    cancel: &'s dyn Fn() -> bool,
    cancelled: Cell<bool>,
    lookahead: Cell<usize>,
    depth: usize,
    issues: Vec<Issue<L::Kind>>,
}
/// Complete green tree and bounded reports.
pub type Output<K> = (GreenNode, Vec<Issue<K>>);

impl<L: Grammar> Production<L::Kind> for Parser<'_, L> {
    type Mark = ();
    fn begin(&mut self, k: L::Kind) {
        self.space();
        self.out.start_node(L::kind_to_raw(k));
        self.depth += 1;
    }
    fn end(&mut self, (): ()) {
        self.depth -= 1;
        self.out.finish_node();
    }
}
impl<'s, L: Grammar> Parser<'s, L> {
    /// Parse into a single root. Reject input outside Rowan's address space.
    pub fn parse(
        text: &'s str,
        root: L::Kind,
        body: impl FnOnce(&mut Self),
    ) -> Option<Output<L::Kind>> {
        Self::entry(text, root, None, &|| false, body).ok()
    }

    /// Parse exactly this window, never exposing following bytes to the scanner.
    /// Checkpoints return true to abandon the entire result.
    pub fn entry(
        text: &'s str,
        root: L::Kind,
        provided: Option<&[Lexeme<L::Kind>]>,
        cancel: &'s dyn Fn() -> bool,
        body: impl FnOnce(&mut Self),
    ) -> Result<Output<L::Kind>, ParseError> {
        let end = u32::try_from(text.len()).map_err(|_| ParseError::TooLarge)?;
        let mut tokens = Vec::new();
        let mut offset = 0;
        if cancel() {
            return Err(ParseError::Cancelled);
        }
        if let Some(input) = provided {
            for (i, t) in input.iter().enumerate() {
                if i % 128 == 0 && cancel() {
                    return Err(ParseError::Cancelled);
                }
                let r = &t.bytes;
                if r.start != offset
                    || r.end < offset
                    || !text.is_char_boundary(r.end as usize)
                    || !L::terminal(t.kind)
                    || (r.is_empty() && (t.kind == L::SPACE || t.kind == L::ERROR))
                {
                    return Err(ParseError::InvalidToken(i));
                }
                tokens.push(Token {
                    kind: t.kind,
                    len: r.end - offset,
                });
                offset = r.end;
            }
            if offset != end {
                return Err(ParseError::InvalidToken(input.len()));
            }
        } else {
            while offset < end {
                if tokens.len() % 128 == 0 && cancel() {
                    return Err(ParseError::Cancelled);
                }
                let t = L::scan_checked(&text[offset as usize..], cancel)
                    .ok_or(ParseError::Cancelled)?;
                assert!(t.len > 0 && t.len <= end - offset && t.kind != L::EOF);
                offset += t.len;
                tokens.push(t);
            }
        }
        if cancel() {
            return Err(ParseError::Cancelled);
        }
        let mut p = Self {
            out: Builder::new(text),
            input: Input::new(tokens),
            offset: 0,
            rule: root,
            field: None,
            cancel,
            cancelled: Cell::new(false),
            lookahead: Cell::new(0),
            depth: 0,
            issues: Vec::new(),
        };
        p.out.start_node(L::kind_to_raw(root));
        body(&mut p);
        p.space();
        if p.current() != L::EOF {
            p.stop(IssueKind::Trailing);
        }
        p.out.finish_node();
        if p.cancelled.get() || cancel() {
            return Err(ParseError::Cancelled);
        }
        Ok((p.out.finish(), p.issues))
    }
    fn emit(&mut self) {
        if self.cancelled.get() || self.input.position().is_multiple_of(128) && (self.cancel)() {
            self.cancelled.set(true);
            self.input.exhaust();
            return;
        }
        let t = self.input.bump().expect("token before EOF");
        self.offset += t.len;
        self.out.token(L::kind_to_raw(t.kind), t.len);
    }
    fn space(&mut self) {
        while self.input.peek(0).is_some_and(|t| t.kind == L::SPACE) {
            self.emit();
        }
    }
    /// Look ahead past whitespace.
    pub fn current(&self) -> L::Kind {
        // Recovery can advance through a long run of separate comment tokens.
        // Cache the absolute index so repeated predictions stay linear.
        let start = self.input.position();
        let mut i = self.lookahead.get().max(start);
        while let Some(t) = self.input.peek(i - start) {
            if t.kind != L::SPACE {
                self.lookahead.set(i);
                return t.kind;
            }
            i += 1;
            if i.is_multiple_of(128) && (self.cancel)() {
                self.cancelled.set(true);
                return L::EOF;
            }
        }
        self.lookahead.set(i);
        L::EOF
    }
    fn report(&mut self, kind: IssueKind, expected: &[L::Kind]) {
        self.space();
        if self.issues.len() < 64 {
            let len = self.input.peek(0).map_or(0, |t| t.len);
            self.issues.push(Issue {
                bytes: self.offset..self.offset + len,
                expected: Expected(
                    expected
                        .iter()
                        .copied()
                        .enumerate()
                        .filter_map(|(i, k)| (!expected[..i].contains(&k)).then_some(k))
                        .collect(),
                ),
                kind,
                rule: self.rule,
                field: self.field,
                insertion: (kind == IssueKind::Missing).then_some(self.offset),
                message: kind.message(),
            });
        }
    }
    /// Report a missing alternative, preserving the next token for the caller.
    pub fn missing(&mut self, kinds: &[L::Kind]) {
        self.report(IssueKind::Missing, kinds)
    }
    /// Consume a required token or report its absence without consuming a sibling.
    pub fn expect(&mut self, k: L::Kind) {
        if self.current() == k {
            self.space();
            if !self.cancelled.get() {
                self.emit()
            }
        } else {
            self.missing(&[k]);
        }
    }
    fn stop(&mut self, kind: IssueKind) {
        self.report(kind, &[]);
        self.out.start_node(L::kind_to_raw(L::ERROR));
        while self.input.peek(0).is_some() {
            self.emit();
        }
        self.out.finish_node();
    }
    /// Track a named field even when prediction fails before opening its node.
    pub fn in_field(&mut self, k: L::Kind, body: impl FnOnce(&mut Self)) {
        let old = self.field.replace(k);
        body(self);
        self.field = old;
    }
    /// Emit a field node without treating the field as a grammar production.
    pub fn slot(&mut self, k: L::Kind, body: impl FnOnce(&mut Self)) {
        if self.depth >= L::NESTING_LIMIT.min(128) {
            self.stop(IssueKind::NestingLimit);
            return;
        }
        scoped(self, k, body)
    }
    /// A balanced rule or named field. Bound mutually recursive rules.
    pub fn node(&mut self, k: L::Kind, body: impl FnOnce(&mut Self)) {
        if self.depth >= L::NESTING_LIMIT.min(128) {
            self.stop(IssueKind::NestingLimit);
            return;
        }
        let old = std::mem::replace(&mut self.rule, k);
        scoped(self, k, body);
        self.rule = old;
    }
    /// Repeat until a following token or EOF. Group skipped input into error nodes.
    pub fn repeat(
        &mut self,
        first: &[L::Kind],
        follow: &[L::Kind],
        required: bool,
        mut read: impl FnMut(&mut Self),
    ) {
        let mut seen = false;
        loop {
            let k = self.current();
            if first.contains(&k) {
                let at = self.input.position();
                read(self);
                if at == self.input.position() {
                    self.stop(IssueKind::NoProgress);
                    return;
                }
                seen = true;
            } else if k == L::EOF || follow.contains(&k) {
                if required && !seen {
                    self.missing(first);
                }
                return;
            } else {
                self.report(IssueKind::Unexpected, first);
                if self.cancelled.get() {
                    return;
                }
                self.out.start_node(L::kind_to_raw(L::ERROR));
                loop {
                    self.emit();
                    let next = self.current();
                    if next == L::EOF || first.contains(&next) || follow.contains(&next) {
                        break;
                    }
                }
                self.out.finish_node();
            }
        }
    }
    /// Wrap infix subtrees using the same binding algorithm as AST parsers.
    pub fn infix(
        &mut self,
        binary: L::Kind,
        atom: fn(&mut Self),
        binding: fn(L::Kind) -> Option<Binding>,
    ) {
        let depth = self.depth;
        let mut chain = Chain {
            parser: self,
            binary,
            atom,
            binding,
            count: 0,
        };
        if precedence::expression(&mut chain).is_err() {
            self.depth = depth;
            self.stop(IssueKind::ExpressionLimit);
        }
    }
}

struct Chain<'a, 's, L: Grammar> {
    parser: &'a mut Parser<'s, L>,
    binary: L::Kind,
    atom: fn(&mut Parser<'s, L>),
    binding: fn(L::Kind) -> Option<Binding>,
    count: usize,
}
impl<L: Grammar> InfixParser for Chain<'_, '_, L> {
    type Value = Checkpoint;
    type Op = L::Kind;
    type Error = ();
    fn primary(&mut self) -> Result<Checkpoint, ()> {
        self.parser.space();
        let start = self.parser.out.checkpoint();
        (self.atom)(self.parser);
        Ok(start)
    }
    fn operator(&self) -> Option<(Binding, L::Kind)> {
        let k = self.parser.current();
        Some(((self.binding)(k)?, k))
    }
    fn shift(&mut self, _: Option<L::Kind>, op: L::Kind) -> Result<(), ()> {
        self.count += 1;
        if self.count > 128 || self.parser.depth >= L::NESTING_LIMIT.min(128) {
            return Err(());
        }
        self.parser.depth += 1;
        self.parser.expect(op);
        Ok(())
    }
    fn reduce(&mut self, start: Checkpoint, _: L::Kind, _: Checkpoint) -> Result<Checkpoint, ()> {
        self.parser.depth -= 1;
        self.parser
            .out
            .start_node_at(start, L::kind_to_raw(self.binary));
        self.parser.out.finish_node();
        Ok(start)
    }
}
