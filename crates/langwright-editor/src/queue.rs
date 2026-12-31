use std::{
    collections::VecDeque,
    sync::{Arc, Weak},
};

/// A single worker with ordered, revision-bound requests. IDs must be
/// unique while outstanding. A cancelled job occupies its slot until the
/// worker returns, but loses its publication right immediately.
pub struct SerialQueue<I, T> {
    pending: VecDeque<(I, u64, T)>,
    active: Option<Active<I>>,
}
enum Active<I> {
    Running(I, u64, Arc<()>),
    Cancelled,
}
impl<I, T> Default for SerialQueue<I, T> {
    fn default() -> Self {
        Self {
            pending: VecDeque::new(),
            active: None,
        }
    }
}
impl<I: Eq, T> SerialQueue<I, T> {
    /// Add a job for this revision.
    pub fn push(&mut self, id: I, revision: u64, job: T) {
        self.pending.push_back((id, revision, job))
    }
    /// Revoke an active request or remove a pending one.
    pub fn cancel(&mut self, id: &I) -> Option<()> {
        if matches!(&self.active,Some(Active::Running(i,..)) if i==id) {
            self.active = Some(Active::Cancelled);
        } else {
            let i = self.pending.iter().position(|(i, ..)| i == id)?;
            self.pending.remove(i);
        }
        Some(())
    }
    /// Whether a response is still outstanding from the worker.
    pub fn busy(&self) -> bool {
        self.active.is_some()
    }
    /// Whether a live request is servicing this revision.
    pub fn analyzing(&self, revision: u64) -> bool {
        matches!(&self.active,Some(Active::Running(_,r,lease)) if *r==revision && Arc::strong_count(lease)>0)
    }
    /// Claim an idle worker directly. Poll the weak lease without upgrading
    /// it. Panics if another request already holds the worker.
    pub fn start(&mut self, id: I, revision: u64) -> Weak<()> {
        assert!(!self.busy());
        let lease = Arc::new(());
        let wanted = Arc::downgrade(&lease);
        self.active = Some(Active::Running(id, revision, lease));
        wanted
    }
    /// Claim the next job, or return a stale ID for the caller to reject.
    pub fn dispatch(&mut self, current: u64) -> Option<Result<(T, Weak<()>), I>> {
        if self.busy() {
            return None;
        }
        let (id, revision, job) = self.pending.pop_front()?;
        if revision != current {
            return Some(Err(id));
        }
        Some(Ok((job, self.start(id, revision))))
    }
    /// Release the slot. Publish only if true and the revision still agrees.
    pub fn complete(&mut self) -> bool {
        matches!(self.active.take(), Some(Active::Running(..)))
    }
}
