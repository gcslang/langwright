//! Independent use of the compiled grammar and editor surface.
use langwright_folio::{
    Revision,
    syntax::{self, Declaration, Document, Element, Kind},
};
use langwright_source::Source;
use lsp_types::{Position, Range, TextDocumentContentChangeEvent as Change};
const GOOD: &str = include_str!("../fixtures/main.folio");
const BAD: &str = include_str!("../fixtures/broken.folio");

fn open(text: &str) -> Revision {
    Revision::open(Source::new(text)).unwrap()
}

#[test]
fn fields_and_precedence() {
    let r = open(GOOD);
    assert!(r.diagnostics.is_empty(), "{:?}", r.diagnostics);
    let doc = Document::cast(r.syntax.root.clone()).unwrap();
    let mut items = doc.items();
    let decl = items.next().unwrap().as_Declaration().unwrap();
    assert_eq!(decl.name().unwrap().text(), "count");
    assert_eq!(decl.annotation().unwrap().text(), "Int");
    let expr = decl
        .initializer()
        .unwrap()
        .value()
        .unwrap()
        .value()
        .unwrap();
    assert_eq!(expr.operator().unwrap().text(), "+");
    assert_eq!(
        expr.left()
            .unwrap()
            .atom()
            .unwrap()
            .as_Number()
            .unwrap()
            .text(),
        "2"
    );
    assert_eq!(expr.right().unwrap().operator().unwrap().text(), "*");
    assert!(
        items
            .next()
            .unwrap()
            .as_Declaration()
            .unwrap()
            .initializer()
            .is_none()
    );
    let page = items.next().unwrap().as_Element().unwrap();
    assert_eq!(
        page.attributes().next().unwrap().key().unwrap().text(),
        "width"
    );
    assert_eq!(page.children().count(), 2);
    assert_eq!(page.closing().unwrap().text(), "page");
    let groups = |text: &str| {
        syntax::parse(text)
            .unwrap()
            .root
            .descendants()
            .filter(|n| n.kind() == Kind::Binary)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        groups(GOOD),
        ["2 + 3 * 4", "3 * 4", "count ^ 2 ^ 3", "2 ^ 3"]
    );
    assert_eq!(groups("let n:Int=9-3-1;"), ["9-3-1", "9-3"]);
    assert_eq!(groups("let n:Int=(1+2)*3;"), ["(1+2)*3", "1+2"]);
}
#[test]
fn fixture_reports_are_exact_and_empty_roles_do_not_shift() {
    let r = open(BAD);
    let mut actual = r
        .diagnostics
        .iter()
        .map(|d| format!("{:?} {}", d.primary.span.bytes(), d.message))
        .collect::<Vec<_>>();
    actual.sort();
    assert_eq!(
        actual.join("\n"),
        include_str!("../fixtures/broken.errors").trim_end()
    );
    let first = r
        .syntax
        .root
        .descendants()
        .find_map(Declaration::cast)
        .unwrap();
    assert!(first.name().is_none());
    assert_eq!(first.annotation().unwrap().text(), "Int");
    let panel = r.syntax.root.descendants().find_map(Element::cast).unwrap();
    assert_eq!(
        panel
            .children()
            .next()
            .unwrap()
            .as_Element()
            .unwrap()
            .name()
            .unwrap()
            .text(),
        "row"
    );
}

#[test]
fn invalid_tokens_and_missing_closers_preserve_the_next_declaration() {
    for text in [
        "<x ??>{1} let next:Int;",
        "<x <y></y></x> let next:Int;",
        "# ; let next:Int;",
        "💧 let next:Int;",
    ] {
        let r = open(text);
        assert!(!r.diagnostics.is_empty(), "{text}");
        assert_eq!(r.syntax.root.to_string(), text);
        assert_eq!(
            r.syntax
                .root
                .descendants()
                .find_map(Declaration::cast)
                .unwrap()
                .name()
                .unwrap()
                .text(),
            "next"
        );
    }
    let doc = Document::cast(open("# hello world;").syntax.root).unwrap();
    assert_eq!(
        doc.items()
            .next()
            .unwrap()
            .as_Note()
            .unwrap()
            .words()
            .count(),
        2
    );
}

#[test]
fn utf16_navigation_edit_and_stale_fix() {
    let r = open("let α:Int;\r\n<x>𐐀{α}</y>");
    assert_eq!(
        r.definition(Position::new(1, 6)),
        Some(Range::new(Position::new(0, 4), Position::new(0, 5)))
    );
    let fix = &r.diagnostics[0].suggestions[0].edits;
    let fixed = Revision::open(r.source.edited(fix).unwrap()).unwrap();
    assert!(fixed.diagnostics.is_empty());
    let next = r
        .change(
            r.source.key(),
            vec![Change {
                range: Some(Range::new(Position::new(1, 6), Position::new(1, 7))),
                text: "missing".into(),
                range_length: None,
            }],
        )
        .unwrap();
    assert!(
        next.diagnostics
            .iter()
            .any(|d| d.message == "unknown name missing")
    );
    assert!(next.source.edited(fix).is_err());
    assert!(next.change(r.source.key(), vec![]).is_none());
    assert!(
        r.change(
            r.source.key(),
            vec![Change {
                range: Some(Range::new(Position::new(1, 4), Position::new(1, 5))),
                text: "".into(),
                range_length: None
            }]
        )
        .is_none()
    );
}

#[test]
fn types_and_names_are_language_owned() {
    for (text, expected) in [
        ("let a:Text=1+2;", "expected Text, found Int"),
        ("let a:Text; let b:Int=a;", "expected Int, found Text"),
        ("let a:Text; <x>{a+2}</x>", "operators require Int"),
        ("let a:Int; let a:Int;", "duplicate declaration"),
    ] {
        assert!(
            open(text).diagnostics.iter().any(|d| d.message == expected),
            "{text}"
        );
    }
}

#[test]
fn prefixes_mutations_and_limits_are_lossless() {
    let check = |s: &str| {
        let tree = syntax::parse(s).unwrap();
        assert_eq!(tree.root.to_string(), s);
        assert!(tree.issues.len() <= 64);
        for i in tree.issues {
            assert!(
                s.get(i.bytes.start as usize..i.bytes.end as usize)
                    .is_some()
            );
        }
    };
    for sample in [GOOD, BAD, "<α>𐐀{π*2}</α>"] {
        for (i, c) in sample.char_indices() {
            check(&sample[..i]);
            let mut text = sample.to_owned();
            text.replace_range(i..i + c.len_utf8(), "💧");
            check(&text);
        }
    }
    for s in [
        "<x>".repeat(2000),
        format!("let x:Int={}1;", "1^".repeat(2000)),
        format!("let x:Int={}1;", "1+".repeat(2000)),
        format!("let x:Int={}1;", "(".repeat(2000)),
    ] {
        check(&s);
        assert!(!syntax::parse(&s).unwrap().issues.is_empty());
    }
}
