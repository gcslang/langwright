//! Delayed tree construction for parsers that rewind during recovery.
use crate::{Builder, Projection, Token};
use rowan::{GreenNode, SyntaxKind};
use std::sync::atomic::{AtomicUsize, Ordering};

// Allocate one ID per recording journal, never one per token.
fn journal_id() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .expect("journal identities exhausted")
}

/// A pending production. Finish in reverse opening order on the same journal.
#[must_use]
pub struct Marker {
    owner: usize,
    serial: usize,
}

struct Open {
    serial: usize,
    event: usize,
}

enum Event {
    Open(SyntaxKind),
    Close,
}

/// Record production boundaries in significant token coordinates. Token
/// spelling and trivia stay with the journal until the tree is requested.
/// A failed production can replace its speculative children with one
/// error node even when the parser resumes before the furthest lookahead.
pub struct Journal<'s, K = SyntaxKind> {
    text: &'s str,
    raw: Vec<(Token<K>, bool)>,
    projection: Projection,
    events: Vec<(usize, Event)>,
    owner: usize,
    next_serial: usize,
    stack: Vec<Open>,
}

impl<'s, K> Journal<'s, K> {
    pub(crate) fn from_lexer(
        text: &'s str,
        projection: Projection,
        raw: Vec<(Token<K>, bool)>,
    ) -> Self {
        Self {
            text,
            projection,
            raw,
            events: Vec::new(),
            owner: if projection == Projection::Lossless {
                journal_id()
            } else {
                0
            },
            next_serial: 0,
            stack: Vec::new(),
        }
    }
    /// Reserved event and open-marker slots for instrumentation.
    pub fn capacities(&self) -> (usize, usize) {
        (self.events.capacity(), self.stack.capacity())
    }

    /// Start before significant token `at`, after its leading trivia.
    pub fn open(&mut self, at: usize, kind: SyntaxKind) -> Marker {
        let mark = Marker {
            owner: self.owner,
            serial: self.next_serial,
        };
        if self.projection == Projection::Lossless {
            self.next_serial = self
                .next_serial
                .checked_add(1)
                .expect("marker identities exhausted");
            self.stack.push(Open {
                serial: mark.serial,
                event: self.events.len(),
            });
            self.events.push((at, Event::Open(kind)));
        }
        mark
    }
    /// End immediately after the last consumed significant token.
    /// Panics for foreign, discarded or out-of-order recording markers.
    pub fn close(&mut self, mark: Marker, at: usize) {
        assert_eq!(mark.owner, self.owner, "foreign marker");
        if self.projection == Projection::InputsOnly {
            return;
        }
        assert_eq!(
            self.stack.last().map(|m| m.serial),
            Some(mark.serial),
            "stale or unbalanced marker"
        );
        assert!(
            self.events.last().unwrap().0 <= at,
            "rewind requires recovery"
        );
        self.stack.pop();
        self.events.push((at, Event::Close));
    }
    /// Discard all children, including unfinished productions, and cover
    /// the actual skipped range with an error node. Diagnostics are host-owned.
    /// Panics for foreign or discarded recording markers.
    pub fn recover(&mut self, mark: Marker, at: usize, error: SyntaxKind) {
        assert_eq!(mark.owner, self.owner, "foreign marker");
        if self.projection == Projection::InputsOnly {
            return;
        }
        // A sibling can reuse an event index but never a discarded serial.
        let depth = self
            .stack
            .iter()
            .rposition(|m| m.serial == mark.serial)
            .expect("stale marker");
        let event = self.stack[depth].event;
        assert!(
            self.events[event].0 <= at,
            "recovery before production start"
        );
        self.stack.truncate(depth + 1);
        self.events.truncate(event + 1);
        self.events[event].1 = Event::Open(error);
        self.close(mark, at);
    }
    /// Replay the lexer-owned stream once. Compiler-only parses return None.
    /// The root owns leading and trailing trivia outside productions.
    /// Panics for unclosed nodes, inconsistent indices or broken byte coverage.
    pub fn build(self, root: SyntaxKind) -> Option<GreenNode>
    where
        K: Into<SyntaxKind>,
    {
        if self.projection == Projection::InputsOnly {
            return None;
        }
        assert!(self.stack.is_empty());
        let mut tree = Builder::new(self.text);
        tree.start_node(root);
        let mut tokens = self.raw.into_iter().peekable();
        let mut index = 0;
        for (at, event) in self.events {
            assert!(at >= index);
            while index < at
                || (matches!(event, Event::Open(_)) && tokens.peek().is_some_and(|t| t.1))
            {
                let (token, trivia) = tokens.next().expect("production past EOF");
                tree.token(token.kind.into(), token.len);
                index += usize::from(!trivia);
            }
            match event {
                Event::Open(kind) => tree.start_node(kind),
                Event::Close => tree.finish_node(),
            }
        }
        for (token, _) in tokens {
            tree.token(token.kind.into(), token.len)
        }
        tree.finish_node();
        Some(tree.finish())
    }
}
