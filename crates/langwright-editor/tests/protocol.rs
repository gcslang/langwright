//! Scheduling and edit ordering independently of a language server.
use langwright_editor::{Encoding, LineIndex, SerialQueue, changed};
use lsp_types::{Position, Range, TextDocumentContentChangeEvent};

#[test]
fn cancelled_work_must_drain_before_dispatch() {
    let mut queue = SerialQueue::default();
    queue.push(1, 9, "old");
    queue.push(2, 10, "current");
    queue.push(3, 10, "pending");
    queue.push(4, 10, "last");
    assert_eq!(queue.dispatch(10).unwrap().unwrap_err(), 1);
    let (job, token) = queue.dispatch(10).unwrap().unwrap();
    assert_eq!(job, "current");
    assert!(queue.analyzing(10));
    assert_eq!(queue.cancel(&2), Some(()));
    assert_eq!(queue.cancel(&2), None);
    assert_eq!(token.strong_count(), 0);
    assert!(!queue.analyzing(10));
    assert!(queue.dispatch(10).is_none());
    assert_eq!(queue.cancel(&3), Some(()));
    assert!(!queue.complete());
    assert_eq!(queue.dispatch(10).unwrap().unwrap().0, "last");
    assert!(queue.complete());
    assert!(!queue.busy());
}

#[test]
fn sequential_edits_use_intermediate_coordinates_and_abort_together() {
    let first = "one\r\ntwo";
    let index = LineIndex::new(first);
    let patch = |line, start, end, text: &str| TextDocumentContentChangeEvent {
        range: Some(Range::new(
            Position::new(line, start),
            Position::new(line, end),
        )),
        range_length: None,
        text: text.into(),
    };
    let insert = patch(0, 0, 3, "😀\nnext");
    let invalid = vec![insert.clone(), patch(0, 1, 2, "broken")];
    assert!(changed(first, Some(&index), invalid, Encoding::Utf16).is_none());
    assert_eq!(index.starts(), &[0, 5]);
    let edits = vec![insert, patch(2, 0, 80, "end")];
    let (text, new) = changed(first, Some(&index), edits, Encoding::Utf16).unwrap();
    assert_eq!(text, "😀\nnext\r\nend");
    assert_eq!(new.unwrap().starts(), LineIndex::new(&text).starts());
}
