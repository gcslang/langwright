//! Scoped reads and cooperative interruption.

use super::{AtomicBool, AtomicU64, Engine, Input, Ordering, Question};
use std::{fmt, sync::Arc};

/// A one-shot request token. Clones cancel the same request. Use a fresh
/// token for a different reader, even when both ask the same question.
#[derive(Clone, Debug, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    /// Signal cancellation from any thread. A completed result already
    /// handed to a host still needs the host's publication check.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Whether cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Request cancellation. Distinct from a language diagnostic or an
/// internal depth restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancelled;

impl fmt::Display for Cancelled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("query request cancelled")
    }
}

impl std::error::Error for Cancelled {}

/// An opaque, process-local stamp. Different engines cannot accidentally
/// accept one another's answers, even at the same revision number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SnapshotId {
    engine: u64,
    revision: u64,
}

pub(super) fn engine_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .expect("exhausted query engine IDs")
}

/// An immutable read lease. Other readers may run concurrently. Input
/// updates need exclusive access after the last lease. To use a result
/// later, retain its stamp and any source data its locations refer to.
pub struct Snapshot<'a, E> {
    engine: &'a Engine<E>,
    cancel: &'a Cancellation,
}

impl<E: Send + Sync + 'static> Snapshot<'_, E> {
    /// The input state pinned for all queries on this lease.
    pub fn id(&self) -> SnapshotId {
        self.engine.snapshot_id()
    }

    /// Ask with cooperative cancellation. Long computations should also
    /// call [checkpoint](crate::Cx::checkpoint) between chunks of work.
    pub fn ask<Q: Question<E>>(&self, key: &Q) -> Result<Q::Answer, Cancelled> {
        self.engine.run(key, Some(self.cancel))
    }
}

type Change<E> = Box<dyn FnOnce(&mut Engine<E>) + Send>;

/// Stage a heterogeneous set of input updates. Validate external data
/// before publication. Dropping this value discards all staged changes.
/// No queries or host callbacks run between updates. As with a single
/// set, key hashing and answer equality must be pure and must not panic.
#[must_use]
pub struct Changes<E>(Vec<Change<E>>);

impl<E> Default for Changes<E> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<E: Send + Sync + 'static> Changes<E> {
    /// Replace an input when published.
    pub fn set<Q: Input<E>>(&mut self, key: Q, answer: Q::Answer) {
        self.0
            .push(Box::new(move |engine| engine.set(&key, answer)));
    }

    /// Re-read a host input on the next demand after publication.
    pub fn invalidate<Q: Input<E>>(&mut self, key: Q) {
        self.0.push(Box::new(move |engine| engine.invalidate(&key)));
    }
}

impl<E: Send + Sync + 'static> Engine<E> {
    /// Identify the current input state for a later publication check.
    pub fn snapshot_id(&self) -> SnapshotId {
        SnapshotId {
            engine: self.id,
            revision: self.revision,
        }
    }

    /// Pin a revision. The host must also pin or revalidate any backing
    /// store consulted by input questions.
    pub fn read<'a>(&'a self, cancel: &'a Cancellation) -> Snapshot<'a, E> {
        Snapshot {
            engine: self,
            cancel,
        }
    }

    /// Apply staged updates in order under one exclusive borrow. Only
    /// the final stamp is observable. Internal revisions may advance by
    /// more than one. An empty update preserves the stamp.
    pub fn publish(&mut self, changes: Changes<E>) -> SnapshotId {
        for apply in changes.0 {
            apply(self);
        }
        self.snapshot_id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CutShort, Cx, Cycle, lock};
    use std::sync::{Barrier, atomic::AtomicUsize, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    struct Host {
        started: Barrier,
        resume: Barrier,
        count: AtomicUsize,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    struct Shared;

    impl Question<Host> for Shared {
        type Answer = u32;

        fn compute(&self, cx: &Cx<'_, Host>) -> Result<u32, CutShort> {
            if cx.env().count.fetch_add(1, Ordering::Relaxed) == 0 {
                cx.env().started.wait();
                cx.env().resume.wait();
            }
            cx.checkpoint()?;
            Ok(23)
        }

        fn recover(&self, _: &Cycle) -> u32 {
            unreachable!()
        }
    }

    #[test]
    fn cancellation_with_a_registered_waiter() {
        for cancel_producer in [true, false] {
            let engine = Engine::new(Host {
                started: Barrier::new(2),
                resume: Barrier::new(2),
                count: AtomicUsize::new(0),
            });
            let a = Cancellation::default();
            let b = Cancellation::default();
            let (send, recv) = mpsc::channel();
            thread::scope(|s| {
                let producer = s.spawn(|| engine.read(&a).ask(&Shared));
                engine.env().started.wait();
                s.spawn(|| send.send(engine.read(&b).ask(&Shared)).unwrap());
                let deadline = Instant::now() + Duration::from_secs(5);
                while lock(&engine.waits).is_empty() && Instant::now() < deadline {
                    thread::yield_now();
                }
                let registered = lock(&engine.waits).len();
                if cancel_producer {
                    a.cancel();
                    engine.env().resume.wait();
                    assert_eq!(producer.join().unwrap(), Err(Cancelled));
                    assert_eq!(recv.recv().unwrap(), Ok(23));
                } else {
                    b.cancel();
                    let result = recv.recv_timeout(Duration::from_secs(5));
                    let remaining = lock(&engine.waits).len();
                    engine.env().resume.wait();
                    assert_eq!(result.unwrap(), Err(Cancelled));
                    assert_eq!(remaining, 0);
                    assert_eq!(producer.join().unwrap(), Ok(23));
                }
                assert_eq!(registered, 1);
            });
            assert!(lock(&engine.waits).is_empty());
            assert_eq!(engine.ask(&Shared), 23);
            assert_eq!(engine.env().count.load(Ordering::Relaxed), 1);
        }
    }
}
