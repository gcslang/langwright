//! The same fallible production on direct, deferred and compiler-only inputs.
use langwright_syntax::{
    Builder, Input, Journal, Lexed, Marker, Production, Projection, Token, productions,
    rowan::{GreenNode, SyntaxKind as K},
};
const ROOT: K = K(0);
const PAIR: K = K(1);
const LETTER: K = K(2);
const SPACE: K = K(3);

trait Emit {
    type Mark;
    fn open(&mut self, at: usize, kind: K) -> Self::Mark;
    fn leaf(&mut self, len: u32);
    fn close(&mut self, at: usize, mark: Self::Mark);
}
impl Emit for Builder<'_> {
    type Mark = ();
    fn open(&mut self, _: usize, kind: K) {
        self.start_node(kind)
    }
    fn leaf(&mut self, len: u32) {
        self.token(LETTER, len)
    }
    fn close(&mut self, _: usize, (): ()) {
        self.finish_node()
    }
}
impl Emit for Journal<'_> {
    type Mark = Marker;
    fn open(&mut self, at: usize, kind: K) -> Marker {
        self.open(at, kind)
    }
    fn leaf(&mut self, _: u32) {}
    fn close(&mut self, at: usize, mark: Marker) {
        self.close(mark, at)
    }
}
struct Parser<'a, B> {
    input: Input<Vec<&'a str>>,
    out: B,
}
impl<B: Emit> Production<K> for Parser<'_, B> {
    type Mark = B::Mark;
    fn begin(&mut self, kind: K) -> Self::Mark {
        self.out.open(self.input.position(), kind)
    }
    fn end(&mut self, mark: Self::Mark) {
        self.out.close(self.input.position(), mark)
    }
}
impl<'a, B: Emit> Parser<'a, B> {
    fn read(&mut self) -> Result<&'a str, usize> {
        let at = self.input.position();
        let word = *self.input.bump().ok_or(at)?;
        self.out.leaf(word.len() as u32);
        Ok(word)
    }
    // Declarative nodes need only Production, even for a deferred backend.
    productions! {
        fn empty { node(PAIR, { node(PAIR, {}) }) }
    }
    productions! {
        fn pair() -> Result<(&'a str,&'a str),usize> = PAIR => |p| {
            let first=p.read()?;
            Ok((first,p.read()?))
        }
    }
}

fn compare(text: &str, mode: Projection) -> Option<GreenNode> {
    let mut lex = Lexed::with_projection(text, mode).unwrap();
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        if c == ' ' {
            lex.trivia(SPACE, end)
        } else {
            lex.token(LETTER, end, |s, _| s)
        }
    }
    if mode == Projection::InputsOnly {
        assert_eq!(lex.raw_capacity(), 0)
    }
    let (values, journal) = lex.finish();
    let mut direct = Parser {
        input: Input::new(values.clone()),
        out: Builder::new(text),
    };
    direct.out.start_node(ROOT);
    direct.out.token(SPACE, 1);
    direct.empty();
    let answer = direct.pair();
    direct.out.finish_node();
    let expected = direct.out.finish();
    // Leading space, nested declarative node, then the value-returning rule.
    assert_eq!(expected.children().count(), 3);
    let empty = expected.children().nth(1).unwrap().into_node().unwrap();
    assert_eq!(empty.children().next().unwrap().kind(), PAIR);
    let mut deferred = Parser {
        input: Input::new(values),
        out: journal,
    };
    deferred.empty();
    assert_eq!(deferred.pair(), answer);
    assert_eq!(deferred.input.peek(0), None);
    assert_eq!(answer.is_err(), text == " α");
    if mode == Projection::InputsOnly {
        assert_eq!(deferred.out.capacities(), (0, 0));
    }
    let actual = deferred.out.build(ROOT);
    assert_eq!(actual, (mode == Projection::Lossless).then_some(expected));
    actual
}
#[test]
fn return_and_early_error_balance_all_outputs() {
    for text in [" αb", " α"] {
        assert_eq!(
            compare(text, Projection::Lossless).unwrap().to_string(),
            text
        );
        assert!(compare(text, Projection::InputsOnly).is_none());
    }
}
#[test]
fn navigation_on_borrowed_tokens_and_owned_payloads() {
    let raw = [
        Token {
            kind: SPACE,
            len: 1,
        },
        Token {
            kind: LETTER,
            len: 2,
        },
    ];
    let mut input = Input::new(&raw[..]);
    assert_eq!(input.after_trivia(0, |k| k == SPACE), (1, 1));
    assert_eq!(input.significant(0, |t| t.kind == SPACE), Some(&raw[1]));
    input.bump();
    let mark = input.position();
    input.exhaust();
    assert_eq!(input.bump(), None);
    input.rewind(mark);
    assert_eq!(input.bump(), Some(&raw[1]));
    let mut values = Input::new(vec![12u64, 34]);
    values.bump();
    values.rewind(0);
    assert_eq!(values.peek(1), Some(&34));
}

#[test]
fn empty_input_keeps_its_projection_without_any_leaves() {
    for mode in [Projection::InputsOnly, Projection::Lossless] {
        let lex = Lexed::<K, ()>::with_projection("", mode).unwrap();
        let (values, journal) = lex.finish();
        assert!(values.is_empty());
        assert_eq!(journal.build(ROOT).is_some(), mode == Projection::Lossless);
    }
}
