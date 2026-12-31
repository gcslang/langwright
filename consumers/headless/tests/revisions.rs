//! An independent consumer combining source revisions and cached analysis.
use langwright_query::{Cancellation, Changes, CutShort, Cx, Cycle, Engine, Input, Question};
use langwright_source::{Diagnostic, Edit, EditPlan, Invalid, Source, Span};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

#[derive(Default)]
struct Counts {
    checks: AtomicUsize,
    locations: AtomicUsize,
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct Buffer;

impl Input<Counts> for Buffer {}
impl Question<Counts> for Buffer {
    type Answer = Source;
    fn compute(&self, _: &Cx<'_, Counts>) -> Result<Source, CutShort> {
        panic!("the host supplies the initial buffer")
    }
    fn recover(&self, _: &Cycle) -> Source {
        unreachable!()
    }
    fn same(old: &Source, new: &Source) -> bool {
        old.key() == new.key()
    }
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct Name;

impl Question<Counts> for Name {
    type Answer = String;
    fn compute(&self, cx: &Cx<'_, Counts>) -> Result<String, CutShort> {
        Ok(cx.ask(&Buffer)?.text().trim().to_owned())
    }
    fn recover(&self, _: &Cycle) -> String {
        unreachable!()
    }
    fn same(old: &String, new: &String) -> bool {
        old == new
    }
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct Valid;

impl Question<Counts> for Valid {
    type Answer = bool;
    fn compute(&self, cx: &Cx<'_, Counts>) -> Result<bool, CutShort> {
        cx.env().checks.fetch_add(1, Relaxed);
        Ok(cx.ask(&Name)? == "ok")
    }
    fn recover(&self, _: &Cycle) -> bool {
        unreachable!()
    }
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct Report;

impl Question<Counts> for Report {
    type Answer = Option<Diagnostic<Span>>;
    fn compute(&self, cx: &Cx<'_, Counts>) -> Result<Self::Answer, CutShort> {
        if cx.ask(&Valid)? {
            return Ok(None);
        }
        cx.env().locations.fetch_add(1, Relaxed);
        let source = cx.ask(&Buffer)?;
        let start = (source.text().len() - source.text().trim_start().len()) as u64;
        let span = source
            .span(start..start + cx.ask(&Name)?.len() as u64)
            .unwrap();
        Ok(Some(
            Diagnostic::error("unknown name", span.clone()).with_suggestion("replace", span, "ok"),
        ))
    }
    fn recover(&self, _: &Cycle) -> Self::Answer {
        unreachable!()
    }
}

fn plan(report: Diagnostic<Span>) -> EditPlan {
    let mut result = EditPlan::default();
    for edit in report.suggestions.into_iter().next().unwrap().edits {
        result.push(edit).unwrap();
    }
    result
}

#[test]
fn moving_a_name_reuses_its_check_but_relocates_its_fix() {
    let mut db = Engine::new(Counts::default());
    let initial = Source::new("no");
    db.set(&Buffer, initial.clone());
    let token = Cancellation::default();
    let read = db.read(&token);
    let stamp = read.id();
    let old_fix = plan(read.ask(&Report).unwrap().unwrap());
    let moved = initial
        .edited(&[Edit::new(initial.span(0..0).unwrap(), "\r\n")])
        .unwrap();
    let mut batch = Changes::default();
    batch.set(Buffer, moved.clone());
    assert_ne!(db.publish(batch), stamp);
    assert!(matches!(old_fix.prepare([&moved]), Err(Invalid::Source)));
    let updated = db.ask(&Report).unwrap();
    assert_eq!(updated.primary.span.bytes(), 2..4);
    assert_eq!(updated.primary.span.key(), moved.key());
    assert_eq!(db.env().checks.load(Relaxed), 1);
    assert_eq!(db.env().locations.load(Relaxed), 2);
    let corrected = plan(updated).prepare([&moved]).unwrap().pop().unwrap();
    assert_eq!(corrected.text(), "\r\nok");
    db.set(&Buffer, corrected);
    assert_eq!(db.ask(&Report), None);
    assert_eq!(db.env().checks.load(Relaxed), 2);
}
