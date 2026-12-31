//! No filesystem, no compiler, no protocol. A package refers to opaque
//! numbered entries, including entries that have not arrived yet.
use langwright_query::{
    Cancellation, Cancelled, Changes, CutShort, Cx, Cycle, Engine, Input, Question,
};
use std::sync::{
    Barrier,
    atomic::{AtomicUsize, Ordering::Relaxed},
    mpsc,
};
use std::{thread, time::Duration};

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
struct Entry(u32);

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
struct Pair(u32, u32);

#[derive(Default)]
struct Package {
    reads: AtomicUsize,
    builds: AtomicUsize,
}

impl Input<Package> for Entry {}

impl Question<Package> for Entry {
    type Answer = Option<u32>;

    fn compute(&self, cx: &Cx<'_, Package>) -> Result<Self::Answer, CutShort> {
        cx.env().reads.fetch_add(1, Relaxed);
        Ok(None)
    }
    fn recover(&self, _: &Cycle) -> Self::Answer {
        unreachable!()
    }
    fn same(old: &Self::Answer, new: &Self::Answer) -> bool {
        old == new
    }
}

impl Question<Package> for Pair {
    type Answer = Option<(u32, u32)>;

    fn compute(&self, cx: &Cx<'_, Package>) -> Result<Self::Answer, CutShort> {
        cx.env().builds.fetch_add(1, Relaxed);
        let Some(a) = cx.ask(&Entry(self.0))? else {
            return Ok(None);
        };
        Ok(cx.ask(&Entry(self.1))?.map(|b| (a, b)))
    }
    fn recover(&self, _: &Cycle) -> Self::Answer {
        unreachable!()
    }
}

#[test]
fn absent_inputs_are_dependencies_and_batches_are_exclusive() {
    let mut db = Engine::new(Package::default());
    let token = Cancellation::default();
    let read = db.read(&token);
    let original = read.id();
    assert_ne!(original, Engine::new(Package::default()).snapshot_id());
    assert_eq!(read.ask(&Pair(1, 2)), Ok(None));
    let mut batch = Changes::default();
    batch.set(Entry(1), Some(17));
    batch.set(Entry(2), Some(23));
    assert_eq!(read.ask(&Pair(1, 2)), Ok(None));
    let current = db.publish(batch);
    assert_ne!(current, original);
    assert_eq!(db.read(&token).ask(&Pair(1, 2)), Ok(Some((17, 23))));
    let mut discard = Changes::default();
    discard.invalidate(Entry(1));
    drop(discard);
    assert_eq!(db.snapshot_id(), current);
    db.set(&Entry(2), Some(23));
    assert_eq!(db.ask(&Pair(1, 2)), Some((17, 23)));
    assert_eq!(db.env().builds.load(Relaxed), 2);
    db.invalidate(&Entry(1));
    assert_eq!(db.ask(&Pair(1, 2)), None);
    db.invalidate(&Entry(2)); // edge removed when entry 1 disappeared
    assert_eq!(db.ask(&Pair(1, 2)), None);
    assert_eq!(db.env().reads.load(Relaxed), 2);
    assert_eq!(db.env().builds.load(Relaxed), 3);
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
struct Decode;
struct Gate {
    entered: Barrier,
    resume: Barrier,
    count: AtomicUsize,
}

impl Question<Gate> for Decode {
    type Answer = u32;
    fn compute(&self, cx: &Cx<'_, Gate>) -> Result<u32, CutShort> {
        let gate = cx.env();
        if gate.count.fetch_add(1, Relaxed) == 0 {
            gate.entered.wait();
            gate.resume.wait();
        }
        // Deliberately mishandle interruption. The engine must still
        // refuse to cache this bogus result.
        if cx.checkpoint().is_err() {
            return Ok(999);
        }
        Ok(42)
    }
    fn recover(&self, _: &Cycle) -> u32 {
        unreachable!()
    }
}

fn gated() -> Engine<Gate> {
    Engine::new(Gate {
        entered: Barrier::new(2),
        resume: Barrier::new(2),
        count: AtomicUsize::new(0),
    })
}

#[test]
fn cancelled_reader_can_leave_before_producer_returns() {
    let db = gated();
    let cancel = Cancellation::default();
    let owner = Cancellation::default();
    let (tx, rx) = mpsc::channel();
    thread::scope(|s| {
        let producer = s.spawn(|| db.read(&owner).ask(&Decode));
        db.env().entered.wait();
        s.spawn(|| tx.send(db.read(&cancel).ask(&Decode)).unwrap());
        cancel.cancel();
        let outcome = rx.recv_timeout(Duration::from_secs(2));
        db.env().resume.wait();
        assert_eq!(outcome.unwrap(), Err(Cancelled));
        assert_eq!(producer.join().unwrap(), Ok(42));
    });
    assert_eq!(db.ask(&Decode), 42);
    assert_eq!(db.env().count.load(Relaxed), 1);
}

#[test]
fn cancelled_producer_does_not_publish_or_restart() {
    let db = gated();
    let cancel = Cancellation::default();
    thread::scope(|s| {
        let producer = s.spawn(|| db.read(&cancel).ask(&Decode));
        db.env().entered.wait();
        cancel.cancel();
        db.env().resume.wait();
        assert_eq!(producer.join().unwrap(), Err(Cancelled));
    });
    assert_eq!(db.take_restarts(), 0);
    assert_eq!(db.ask(&Decode), 42);
    assert_eq!(db.read(&cancel).ask(&Decode), Err(Cancelled));
    assert_eq!(db.env().count.load(Relaxed), 2);
}
