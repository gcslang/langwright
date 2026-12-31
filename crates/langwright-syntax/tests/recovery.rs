//! A rewinding parser can discard events without discarding source.
use langwright_syntax::{Journal, Lexed, rowan::SyntaxKind as K};

fn journal(text: &str) -> Journal<'_> {
    let mut lexer = Lexed::new(text).unwrap();
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        if c == ' ' {
            lexer.trivia(K(5), end)
        } else {
            lexer.token(K(5), end, |_, _| ())
        }
    }
    lexer.finish().1
}

#[test]
fn rewind_to_an_earlier_boundary_and_keep_the_next_sibling() {
    let text = " α+ b ";
    let mut log = journal(text);
    let statement = log.open(0, K(1));
    let expression = log.open(0, K(2));
    log.close(expression, 3);
    let _unfinished = log.open(3, K(3));
    log.recover(statement, 2, K(4));
    let next = log.open(2, K(1));
    log.close(next, 3);
    let root = log.build(K(0)).unwrap();
    assert_eq!(root.to_string(), text);
    let children: Vec<_> = root
        .children()
        .map(|c| (c.kind().0, c.to_string()))
        .collect();
    assert_eq!(
        children,
        [
            (5, " ".into()),
            (4, "α+".into()),
            (5, " ".into()),
            (1, "b".into()),
            (5, " ".into())
        ]
    );
}

#[test]
fn empty_nodes_do_not_consume_the_next_token() {
    let mut log = journal("x");
    let outer = log.open(0, K(1));
    let inner = log.open(0, K(2));
    log.close(inner, 0);
    log.close(outer, 0);
    let root = log.build(K(0)).unwrap();
    assert_eq!(root.children().next().unwrap().to_string(), "");
    assert_eq!(root.to_string(), "x");
}

#[test]
fn borrowed_inputs_and_trivia_share_boundaries() {
    let text = String::from("π\r\n12");
    let mut stream = langwright_syntax::Lexed::new(&text).unwrap();
    stream.token(K(1), 2, |s, r| (s, r));
    stream.trivia(K(2), 4);
    stream.token(K(3), 6, |s, r| (s, r));
    let (inputs, log) = stream.finish();
    assert_eq!(inputs, [("π", 0..2), ("12", 4..6)]);
    let root = log.build(K(0)).unwrap();
    assert_eq!(root.to_string(), text);
}

#[test]
fn discarded_grandchild_cannot_close_or_replace_a_sibling_at_the_same_event() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    for recover in [false, true] {
        let mut log = journal("ab");
        let parent = log.open(0, K(1));
        let _child = log.open(0, K(2));
        let discarded = log.open(0, K(3));
        log.recover(parent, 1, K(4));
        // The error node occupied events 0 and 1. Event 2 now belongs to b.
        let sibling = log.open(1, K(6));
        let rejected = catch_unwind(AssertUnwindSafe(|| {
            if recover {
                log.recover(discarded, 2, K(4));
            } else {
                log.close(discarded, 2);
            }
        }));
        assert!(rejected.is_err());
        log.close(sibling, 2);
        let root = log.build(K(0)).unwrap();
        let last = root.children().last().unwrap();
        assert_eq!(last.kind(), K(6));
        assert_eq!(last.to_string(), "b");
    }
}

#[test]
fn markers_are_local_to_a_recording_journal() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let mut a = journal("a");
    let mut b = journal("b");
    let foreign = a.open(0, K(1));
    let local = b.open(0, K(1));
    assert!(catch_unwind(AssertUnwindSafe(|| b.close(foreign, 1))).is_err());
    b.close(local, 1);
    assert_eq!(b.build(K(0)).unwrap().to_string(), "b");
}
