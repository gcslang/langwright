//! Generated entry contracts across scanning, recovery and cancellation.
use langwright_folio::syntax::{Kind as K, ParseEntry as E, parse_entry};
use langwright_syntax::predict::{IssueKind, Lexeme, ParseError};
use std::cell::Cell;

#[test]
fn bounded_expression_and_structured_recovery() {
    let host = "x + } /><Profile />";
    let body = &host[..host.find('}').unwrap()];
    let tree = parse_entry(E::Expr, body, None, &|| false).unwrap();
    assert_eq!(tree.root.kind(), K::Expr);
    assert_eq!(tree.root.to_string(), body);
    let issue = &tree.issues[0];
    assert_eq!(issue.kind, IssueKind::Missing);
    assert_eq!(issue.rule, K::Atom);
    assert!(issue.expected.matches(&[K::Word, K::Number, K::LParen]));
    assert_eq!(issue.insertion, Some(4));
    let bad = parse_entry(E::Declaration, "let : Int;", None, &|| false).unwrap();
    assert_eq!(bad.issues[0].field, Some(K::Slot_Declaration_name));
    assert_eq!(bad.issues[0].insertion, Some(4));
}
#[test]
fn supplied_tokens_keep_spelling_and_virtual_anchors() {
    let text = "let λ:Int";
    let mut tokens = vec![];
    for (kind, bytes) in [
        (K::Let, 0..3),
        (K::Space, 3..4),
        (K::Word, 4..6),
        (K::Colon, 6..7),
        (K::Word, 7..10),
        (K::Semi, 10..10),
    ] {
        tokens.push(Lexeme { kind, bytes });
    }
    let read = |t: &[_]| parse_entry(E::Declaration, text, Some(t), &|| false);
    let tree = read(&tokens).unwrap();
    assert!(tree.issues.is_empty());
    assert_eq!(tree.root.to_string(), text);
    let semi = tree.root.last_token().unwrap();
    assert_eq!(semi.kind(), K::Semi);
    assert!(semi.text_range().is_empty());
    for (kind, bytes) in [
        (K::Word, 4..5),
        (K::Word, 3..6),
        (K::Word, 6..6),
        (K::Eof, 4..6),
        (K::Expr, 4..6),
        (K::Space, 4..4),
    ] {
        tokens[2] = Lexeme { kind, bytes };
        assert_eq!(read(&tokens).err(), Some(ParseError::InvalidToken(2)));
    }
    assert_eq!(read(&tokens[..2]).err(), Some(ParseError::InvalidToken(2)));
}
#[test]
fn cancellation_inside_tokens_and_recovery_discards_partial_trees() {
    for text in [
        "a".repeat(4096),
        " ".repeat(4096),
        "1".repeat(4096),
        format!("\"{}", "λ".repeat(4096)),
    ] {
        let polls = Cell::new(0);
        let stop = || {
            polls.set(polls.get() + 1);
            polls.get() == 5
        };
        assert_eq!(
            parse_entry(E::Expr, &text, None, &stop).err(),
            Some(ParseError::Cancelled)
        );
    }
    let tokens = (0..512)
        .map(|i| Lexeme {
            kind: K::Error,
            bytes: i..i + 1,
        })
        .collect::<Vec<_>>();
    let polls = Cell::new(0);
    let stop = || {
        polls.set(polls.get() + 1);
        polls.get() == 8
    };
    assert_eq!(
        parse_entry(E::Document, &"?".repeat(512), Some(&tokens), &stop).err(),
        Some(ParseError::Cancelled)
    );
    assert!(
        parse_entry(E::Expr, "1", None, &|| false)
            .unwrap()
            .issues
            .is_empty()
    );
}
