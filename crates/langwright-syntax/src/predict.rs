//! Runtime for Rust emitted by langwright-grammar. The grammar is compiled
//! into functions. This module owns cursor movement, trivia and recovery.
use crate::{
    Builder, Input, Production, Token,
    precedence::{self, Binding, InfixParser},
    scoped,
};
use rowan::{Checkpoint, GreenNode, Language};
use std::ops::Range;

/// A source-relative syntax error. Expected kinds stay available to editors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue<K> {
    /// Unexpected token, or empty range at EOF.
    pub bytes: Range<u32>,
    /// Alternatives in deterministic order.
    pub expected: Vec<K>,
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
}

/// One parse of an immutable UTF-8 input.
pub struct Parser<'s, L: Grammar> {
    out: Builder<'s>,
    input: Input<Vec<Token<L::Kind>>>,
    offset: u32,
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
        u32::try_from(text.len()).ok()?;
        let mut rest = text;
        let mut tokens = Vec::new();
        while !rest.is_empty() {
            let t = L::scan(rest);
            assert!(t.len > 0 && t.kind != L::EOF);
            rest = &rest[t.len as usize..];
            tokens.push(t);
        }
        let mut p = Self {
            out: Builder::new(text),
            input: Input::new(tokens),
            offset: 0,
            depth: 0,
            issues: Vec::new(),
        };
        p.out.start_node(L::kind_to_raw(root));
        body(&mut p);
        p.space();
        if p.current() != L::EOF {
            p.stop("unexpected trailing input");
        }
        p.out.finish_node();
        Some((p.out.finish(), p.issues))
    }
    fn emit(&mut self) {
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
        self.input
            .significant(0, |t| t.kind == L::SPACE)
            .map_or(L::EOF, |t| t.kind)
    }
    fn report(&mut self, message: &'static str, expected: &[L::Kind]) {
        self.space();
        if self.issues.len() < 64 {
            let len = self.input.peek(0).map_or(0, |t| t.len);
            self.issues.push(Issue {
                bytes: self.offset..self.offset + len,
                expected: expected.to_vec(),
                message,
            });
        }
    }
    /// Report a missing alternative, preserving the next token for the caller.
    pub fn missing(&mut self, kinds: &[L::Kind]) {
        self.report("expected syntax", kinds)
    }
    /// Consume a required token or report its absence without consuming a sibling.
    pub fn expect(&mut self, k: L::Kind) {
        if self.current() == k {
            self.space();
            self.emit()
        } else {
            self.missing(&[k]);
        }
    }
    fn stop(&mut self, message: &'static str) {
        self.report(message, &[]);
        self.out.start_node(L::kind_to_raw(L::ERROR));
        while self.input.peek(0).is_some() {
            self.emit();
        }
        self.out.finish_node();
    }
    /// A balanced rule or named field. Bound mutually recursive rules.
    pub fn node(&mut self, k: L::Kind, body: impl FnOnce(&mut Self)) {
        if self.depth >= L::NESTING_LIMIT.min(128) {
            self.stop("nesting limit exceeded");
            return;
        }
        scoped(self, k, body)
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
                    self.stop("rule made no progress");
                    return;
                }
                seen = true;
            } else if k == L::EOF || follow.contains(&k) {
                if required && !seen {
                    self.missing(first);
                }
                return;
            } else {
                self.report("unexpected input", first);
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
            self.stop("expression limit exceeded");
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
