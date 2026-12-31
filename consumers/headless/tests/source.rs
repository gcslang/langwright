//! Integration tests of a host translating parse results into checked edits.
use langwright_source::{
    Applicability, Diagnostic, Edit, EditPlan, Encoding::*, Invalid, Position, Source,
};

#[test]
fn reuse_requires_exact_text_and_rebinds_all_locations() {
    let first = Source::new("a + x");
    let second = Source::new("a + x");
    let report = first
        .relative(
            Diagnostic::error("unknown name", 4..5)
                .with_primary_label("here")
                .with_related(0..1, "in scope")
                .with_edits(
                    "replace",
                    vec![Edit::new(4..5, "a")],
                    Applicability::Possible,
                ),
        )
        .unwrap();
    let a = report.attach(&first).unwrap();
    let b = report.attach(&second).unwrap();
    assert_ne!(a.primary.span, b.primary.span);
    assert_eq!(b.primary.span.key(), second.key());
    assert_eq!(b.secondary[0].span.key(), second.key());
    assert_eq!(first.slice(&b.primary.span), Err(Invalid::Source));
    assert_eq!(report.attach(&Source::new("x + a")), Err(Invalid::Source));
    let edits = &b.suggestions[0].edits;
    assert!(matches!(first.edited(edits), Err(Invalid::Source)));
    let updated = second.edited(edits).unwrap();
    assert_eq!(updated.text(), "a + a");
    assert_eq!(updated.key().id(), second.key().id());
    assert_ne!(updated.key(), second.edited(edits).unwrap().key());
    assert!(matches!(updated.edited(edits), Err(Invalid::Source)));
    assert!(matches!(
        first.relative(Diagnostic::error("x", 0..1).with_suggestion("oops", 5..6, "a")),
        Err(Invalid::Range)
    ));
}

#[test]
fn edits_guard_both_targets_and_read_only_inputs() {
    let a = Source::new("apple");
    let b = Source::new("pear");
    let context = Source::new("fruit");
    let stale = context
        .edited(&[Edit::new(context.span(0..5).unwrap(), "words")])
        .unwrap();
    let mut plan = EditPlan::default();
    plan.require(context.key()).unwrap();
    for base in [&a, &b] {
        plan.push(Edit::new(base.span(0..0).unwrap(), "a "))
            .unwrap();
    }
    assert!(matches!(
        plan.prepare([&a, &b, &stale]),
        Err(Invalid::Source)
    ));
    assert!(matches!(plan.prepare([&a, &context]), Err(Invalid::Source)));
    assert_eq!(plan.require(stale.key()), Err(Invalid::Source));
    let result = plan.prepare([&context, &b, &a]).unwrap();
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].text(), "a apple");
    assert_eq!(result[1].text(), "a pear");
    plan.push(Edit::new(b.span(0..2).unwrap(), "")).unwrap();
    assert!(matches!(
        plan.prepare([&a, &b, &context]),
        Err(Invalid::Overlap)
    ));
    assert_eq!((a.text(), b.text()), ("apple", "pear"));
}

#[test]
fn checked_positions_keep_bytes_and_protocol_units_distinct() {
    let s = Source::new("α🦀\r\nx\n");
    let pos = |column| Position { line: 0, column };
    assert_eq!(s.offset(pos(3), Utf16), Some(6));
    assert_eq!(s.offset(pos(2), Utf16), None);
    assert_eq!(s.offset(pos(4), Utf16), None);
    assert_eq!(s.offset(pos(3), Utf8), None);
    assert_eq!(s.position(7, Utf8), None);
    assert_eq!(s.position(10, Utf16), Some(Position { line: 2, column: 0 }));
    assert_eq!(s.span(0..1), Err(Invalid::Range));
    assert_eq!(s.span(2..u64::MAX), Err(Invalid::Range));
    for encoding in [Utf8, Utf16] {
        for i in [0, 2, 6, 8, 9, 10] {
            assert_eq!(
                s.offset(s.position(i, encoding).unwrap(), encoding),
                Some(i)
            );
        }
    }
}

#[test]
fn each_boundary_edit_matches_a_fresh_scan() {
    let original = Source::new("a\r\n😀\nb\rc\r\n\n");
    let _ = original.position(0, Utf8); // exercise the warm incremental path
    let boundaries = (0..=original.text().len() as u64).filter(|i| original.span(*i..*i).is_ok());
    for start in boundaries.clone() {
        for end in boundaries.clone().filter(|end| *end >= start) {
            for inserted in ["", "x", "😀", "\r", "\n", "\r\nz\n"] {
                let edit = Edit::new(original.span(start..end).unwrap(), inserted);
                let updated = original.edited(&[edit]).unwrap();
                let mut expected = original.text().to_owned();
                expected.replace_range(start as usize..end as usize, inserted);
                let fresh = Source::new(expected);
                assert_eq!(updated.text(), fresh.text());
                for i in 0..=fresh.text().len() as u64 {
                    assert_eq!(updated.position(i, Utf16), fresh.position(i, Utf16));
                }
            }
        }
    }
}
