//! A synthetic single-attribute fragment with an external expression hook.
use langwright_query::{CutShort, Cx, Cycle, Engine, Input, Question};
use langwright_source::{Source, Span};
use langwright_syntax::{Builder, Resident, Token, rowan};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

langwright_syntax::kinds! { K, ALL;
    Root, Element, Expression, Word, Space, Open, Assign, Left, Right, Close, Bad, Eof,
}
langwright_syntax::literals! { tag -> K {
    "<" => K::Open, "=" => K::Assign, "{" => K::Left, "/>" => K::Close,
}}
langwright_syntax::literals! { expression -> K { "}" => K::Right, }}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
enum Language {}
impl rowan::Language for Language {
    type Kind = K;
    fn kind_from_raw(raw: rowan::SyntaxKind) -> K {
        ALL[raw.0 as usize]
    }
    fn kind_to_raw(k: K) -> rowan::SyntaxKind {
        rowan::SyntaxKind(k as u16)
    }
}
type Node = rowan::SyntaxNode<Language>;
struct Element(Node);
struct Expression(Node);
impl Expression {
    fn cast(node: Node) -> Option<Self> {
        (node.kind() == K::Expression).then_some(Self(node))
    }
}
impl Element {
    langwright_syntax::children! { binding: Expression[0], }
}

fn lex(mut text: &str) -> Vec<Token<K>> {
    let mut embedded = false;
    let mut tokens = Vec::new();
    while let Some(first) = text.chars().next() {
        let literal = if embedded {
            expression(text)
        } else {
            tag(text)
        };
        let token = literal.unwrap_or_else(|| {
            let (kind, len) = if first.is_alphabetic() {
                (
                    K::Word,
                    text.find(|c: char| !c.is_alphabetic())
                        .unwrap_or(text.len()),
                )
            } else if first.is_whitespace() {
                (K::Space, first.len_utf8())
            } else {
                (K::Bad, first.len_utf8())
            };
            Token {
                kind,
                len: len as u32,
            }
        });
        match token.kind {
            K::Left => embedded = true,
            K::Right => embedded = false,
            _ => {}
        }
        text = &text[token.len as usize..];
        tokens.push(token);
    }
    tokens
}

struct Parser<'a> {
    builder: Builder<'a>,
    tokens: std::collections::VecDeque<Token<K>>,
    errors: usize,
}
impl langwright_syntax::Production<K> for Parser<'_> {
    type Mark = ();
    fn begin(&mut self, kind: K) {
        self.start(kind)
    }
    fn end(&mut self, (): ()) {
        self.finish()
    }
}
impl Parser<'_> {
    fn start(&mut self, k: K) {
        self.builder.start_node(rowan::SyntaxKind(k as u16))
    }
    fn finish(&mut self) {
        self.builder.finish_node()
    }
    fn current(&self) -> K {
        self.tokens.front().map_or(K::Eof, |t| t.kind)
    }
    fn bump(&mut self) {
        loop {
            let t = self.tokens.pop_front().unwrap();
            self.builder.token(rowan::SyntaxKind(t.kind as u16), t.len);
            if self.current() != K::Space {
                break;
            }
        }
    }
    fn missing(&mut self) {
        self.errors += 1;
    }
    fn binding_expr(&mut self) {
        if self.current() == K::Word {
            self.start(K::Expression);
            self.bump();
            self.finish();
        } else {
            self.missing()
        }
    }
    langwright_syntax::productions! {
        fn element {
            node(K::Element,{
                expect(K::Open,missing)
                expect(K::Word,missing)
                expect(K::Word,missing)
                expect(K::Assign,missing)
                expect(K::Left,missing)
                call(binding_expr)
                expect(K::Right,missing)
                expect(K::Close,missing)
            })
        }
    }
    fn handwritten(&mut self) {
        self.start(K::Element);
        for kind in [K::Open, K::Word, K::Word, K::Assign, K::Left] {
            if self.current() == kind {
                self.bump()
            } else {
                self.missing()
            }
        }
        self.binding_expr();
        for kind in [K::Right, K::Close] {
            if self.current() == kind {
                self.bump()
            } else {
                self.missing()
            }
        }
        self.finish();
    }
}
fn parse(text: &str, generated: bool) -> (rowan::GreenNode, usize) {
    let mut p = Parser {
        builder: Builder::new(text),
        tokens: lex(text).into(),
        errors: 0,
    };
    p.start(K::Root);
    if generated {
        p.element()
    } else {
        p.handwritten()
    }
    while p.current() != K::Eof {
        p.missing();
        p.bump()
    }
    p.finish();
    (p.builder.finish(), p.errors)
}

#[test]
fn all_cuts_recover_losslessly() {
    let text = "<Box value={π}/>";
    for i in (0..=text.len()).filter(|&i| text.is_char_boundary(i)) {
        let input = &text[..i];
        let tree = parse(input, true);
        assert_eq!(tree, parse(input, false));
        assert_eq!(tree.0.to_string(), input);
        let element = Element(Node::new_root(tree.0).first_child().unwrap());
        assert_eq!(element.binding().is_some(), input.contains('π'));
        assert_eq!(tree.1 == 0, i == text.len());
    }
}

struct Host {
    syntax: Resident<(rowan::GreenNode, usize)>,
}
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
struct Declaration;
impl Input<Host> for Declaration {}
impl Question<Host> for Declaration {
    type Answer = Source;
    fn compute(&self, _: &Cx<'_, Host>) -> Result<Source, CutShort> {
        unreachable!()
    }
    fn recover(&self, _: &Cycle) -> Source {
        unreachable!()
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
struct Resolve;
impl Question<Host> for Resolve {
    type Answer = Option<Span>;
    fn compute(&self, cx: &Cx<'_, Host>) -> Result<Self::Answer, CutShort> {
        let (green, errors) = cx.env().syntax.get();
        if *errors != 0 {
            return Ok(None);
        }
        let root = Node::new_root(green.clone());
        let expr = Element(root.first_child().unwrap()).binding().unwrap();
        let host = cx.ask(&Declaration)?;
        Ok(host
            .text()
            .find(expr.0.to_string().trim())
            .map(|at| host.span(at as u64..host.text().len() as u64).unwrap()))
    }
    fn recover(&self, _: &Cycle) -> Self::Answer {
        None
    }
}

#[test]
fn host_edit_refreshes_navigation_without_reparsing() {
    let parses = Arc::new(AtomicUsize::new(0));
    let count = parses.clone();
    let input = Source::new("<Box value={π}/>");
    let syntax = Resident::new(input.text().into(), move |text| {
        count.fetch_add(1, Relaxed);
        parse(text, true)
    });
    let mut engine = Engine::new(Host { syntax });
    engine.set(&Declaration, Source::new("π"));
    let old = engine.ask(&Resolve).unwrap();
    engine.set(&Declaration, Source::new("x"));
    assert!(engine.ask(&Resolve).is_none());
    engine.set(&Declaration, Source::new("let π"));
    let new = engine.ask(&Resolve).unwrap();
    assert_ne!(old.key(), new.key());
    assert_eq!(new.bytes(), 4..6);
    let tree = Node::new_root(engine.env().syntax.get().0.clone());
    let expr = Element(tree.first_child().unwrap()).binding().unwrap().0;
    let range = expr.text_range();
    let origin = input
        .span(u64::from(u32::from(range.start()))..u64::from(u32::from(range.end())))
        .unwrap();
    let listing = Source::new(format!("read {expr}"));
    let instruction = listing.span(5..7).unwrap();
    let map_error = |output: &Source| output.slice(&instruction).ok().map(|_| origin.clone());
    assert_eq!(input.slice(&map_error(&listing).unwrap()).unwrap(), "π");
    assert!(map_error(&Source::new(listing.text())).is_none());
    assert_eq!(parses.load(Relaxed), 1);
}

#[test]
fn concurrent_requests_share_one_initializer() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let slot = Resident::new("input".into(), move |text| {
        count.fetch_add(1, Relaxed);
        text.len()
    });
    // Race readers on a cold slot and check the address of the stored answer.
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                assert_eq!(*slot.get(), 5);
                assert!(std::ptr::eq(slot.get(), slot.get()));
            });
        }
    });
    assert_eq!(calls.load(Relaxed), 1);
}

#[test]
fn a_kind_filter_cannot_bypass_a_typed_cast() {
    struct Root(Node);
    impl Root {
        langwright_syntax::children! { wrong: Expression = K::Element, }
    }
    let root = Root(Node::new_root(parse("<Box value={π}/>", true).0));
    assert_eq!(root.0.first_child().unwrap().kind(), K::Element);
    assert!(root.wrong().is_none());
}
