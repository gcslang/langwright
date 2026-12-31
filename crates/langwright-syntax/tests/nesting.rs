//! Handwritten grammars share a depth budget across nested rules and infix shifts.
use langwright_syntax::{
    Token,
    precedence::Binding,
    predict::{Grammar, Parser},
    rowan::{Language, SyntaxKind as K, SyntaxNode},
};

const ROOT: K = K(0);
const PREFIX: K = K(1);
const BINARY: K = K(2);
const BANG: K = K(3);
const POWER: K = K(4);
const LETTER: K = K(5);

macro_rules! grammar {
    ($name:ident $(, $limit:expr)?) => {
        #[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
        enum $name {}

        impl Language for $name {
            type Kind = K;
            fn kind_from_raw(raw: K) -> K { raw }
            fn kind_to_raw(kind: K) -> K { kind }
        }

        impl Grammar for $name {
            const SPACE: K = K(6);
            const ERROR: K = K(7);
            const EOF: K = K(8);
            $(const NESTING_LIMIT: usize = $limit;)?

            fn scan(text: &str) -> Token<K> {
                let c = text.chars().next().unwrap();
                let kind = match c {
                    '!' => BANG,
                    '^' => POWER,
                    c if c.is_whitespace() => Self::SPACE,
                    _ => LETTER,
                };
                Token { kind, len: c.len_utf8() as u32 }
            }
        }
    };
}

grammar!(DefaultDepth);
grammar!(HigherDepth, 96);
grammar!(ExcessiveDepth, usize::MAX);

fn read<L: Grammar<Kind = K>>(p: &mut Parser<'_, L>) {
    if p.current() == BANG {
        p.node(PREFIX, |p| {
            p.expect(BANG);
            read(p);
        });
    } else {
        p.infix(
            BINARY,
            |p| p.expect(LETTER),
            |k| (k == POWER).then_some(Binding::Right(1)),
        );
    }
}

fn check_boundary<L: Grammar<Kind = K>>(limit: usize) {
    for (prefixes, tail, error) in [
        (limit, " α\r\n", None),
        (limit + 1, " α\r\n", Some(("nesting limit exceeded", limit))),
        // The second operator shifts while the first is still pending.
        (limit - 2, " α^β^γ\r\n", None),
        (
            limit - 1,
            " α^β^γ\r\n",
            Some(("expression limit exceeded", limit - 1 + " α^β".len())),
        ),
    ] {
        let text = format!("{}{tail}", "!".repeat(prefixes));
        let (tree, issues) = Parser::<L>::parse(&text, ROOT, read::<L>).unwrap();
        assert_eq!(tree.to_string(), text);
        let root = SyntaxNode::<L>::new_root(tree);
        let mut skipped = root.descendants().filter(|n| n.kind() == L::ERROR);
        if let Some((message, at)) = error {
            assert_eq!(issues.len(), 1, "{issues:?}");
            assert_eq!(issues[0].message, message);
            assert_eq!(issues[0].bytes, at as u32..at as u32 + 1);
            assert_eq!(skipped.next().unwrap().to_string(), &text[at..]);
        } else {
            assert!(issues.is_empty(), "{issues:?}");
        }
        assert!(skipped.next().is_none());
    }
}

#[test]
fn default_is_64() {
    assert_eq!(DefaultDepth::NESTING_LIMIT, 64);
    check_boundary::<DefaultDepth>(64);
}

#[test]
fn grammar_can_opt_into_more_nesting() {
    check_boundary::<HigherDepth>(96);
}

#[test]
fn oversized_requests_are_capped_at_128() {
    check_boundary::<ExcessiveDepth>(128);
}
