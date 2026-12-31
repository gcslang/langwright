//! Incremental, typed questions with host-controlled concurrency.
//!
//! A host owns the [Engine] and supplies input keys and query definitions.
//! One immutable [Snapshot] can serve several requests. Results may outlive
//! the read lease, so check [SnapshotId] before publishing them.
//!
//! # What it provides
//!
//! - An answer computed on demand, at most once, and shared between
//!   threads.
//! - A thread that needs an answer another thread is computing waits for it.
//! - A cycle, where an answer needs itself, found and given to the code
//!   that asked as an ordinary answer, never a deadlock or a panic, whether
//!   the cycle stays on one thread or runs across several.
//! - Each answer records which answers it used, so that a changed input
//!   invalidates only what depended on it.
//! - Inputs that can be replaced, such as a file's contents, so that an
//!   editor's unsaved text, or a file changed on disk, can be given without
//!   computing everything again.
//! - No thread started by the language. A host can give a way to run
//!   [`Jobs`] on its own threads, for a request that needs many answers at
//!   once.
//!
//! # Questions, answers and inputs
//!
//! A [`Question`] is a small value that names what is asked, such as "the
//! syntax tree of file 12": its key. It says how its answer is computed,
//! from the environment the engine was made with and from the answers to
//! other questions, which it asks through a [`Cx`]. Asking through the `Cx`
//! is what records the dependency, so a computation must get everything it
//! uses that can change either by asking, or from its own key.
//!
//! An [`Input`] is a question whose answer comes from outside: its
//! computation reads the host, as reading a file's text does, and records
//! no dependencies. An input's answer can be replaced, with
//! [`Engine::set`], or forgotten, with [`Engine::invalidate`], so that it is
//! read again the next time it is asked for. Both take the engine mutably,
//! so no request can be running while an input changes.
//!
//! Answers are cloned out of the engine, so an answer that is large is an
//! [`Arc`] or holds one.
//!
//! # Revisions and dependencies
//!
//! The engine counts **revisions**. Each change to an input starts a new
//! one. Each remembered answer keeps the answers it asked for, in the order
//! it asked, the revision it was last known to be right in, and the
//! revision it last changed in.
//!
//! An answer asked for in a later revision than it was last known to be
//! right in is checked before it is used. Each answer it depends on is
//! brought up to date in turn, which checks it the same way. If none of
//! them has changed since, the answer is still right, and is not computed
//! again. If one has, the answer is computed again. A new answer that is
//! the same as the old one, as [`Question::same`] says, keeps the revision
//! the old one changed in, so that what depends on it is not computed again
//! either: an edit that changes a file's text without changing its
//! declarations need not recheck the files that import it. This is the
//! scheme rustc's incremental compilation calls "red-green", which `salsa`
//! uses too.
//!
//! An input read from the host has no dependencies, so once read it stays
//! right until it is replaced or invalidated.
//!
//! # Threads
//!
//! The engine never starts a thread. Every computation runs on the thread
//! that asked for it, or on a thread a host's [`Jobs`] gives.
//!
//! **Runners.** Each question asked from outside the engine, by
//! [`Engine::ask`], starts a runner: the chain of computations that answer
//! it on one thread, each asking the next. A runner has a stack of the
//! questions it is computing.
//!
//! **Waiting.** An answer that is not known is claimed by the first runner
//! that needs it, which computes it. Another runner that needs it while it
//! is being computed waits, blocking its thread, until it is known, and
//! then uses it. Each answer is computed once however many threads ask for
//! it.
//!
//! **Jobs.** A request that needs many answers at once, such as every file
//! of a module parsed, gives them to [`Engine::ask_all`], which hands them
//! to the host's [`Jobs`] as a set of jobs, one runner each, to run on its
//! threads. Without a host's jobs, [`Sequential`] runs them one after
//! another on the calling thread. The calling thread waits for the jobs to
//! finish, so `ask_all` is for requests, outside any computation: a [`Cx`]
//! cannot run jobs. A computation that handed out jobs and waited for them
//! could be asked for by one of them, a cycle through a wait that the
//! engine cannot see; if one ever needs to, the jobs' runners must be
//! recorded as waited on by the computation's, which the cycle search
//! below can then follow.
//!
//! **Locks.** Many threads asking at once must not all need one lock. The
//! answers to the questions of each type are kept in 64 parts, each with
//! its own lock, chosen by a question's hash. The table of each type is
//! found through one of 16 copies of the list of tables, chosen by the
//! asking thread, and is borrowed rather than shared, so that threads do
//! not all count references to it. Runners are numbered by their thread
//! and a count of that thread's own. An answer whose computation no runner
//! waited for is finished without looking at the waits. The
//! `contention` example compares small independent answers across threads.
//!
//! # Waiting for another thread, and waiting for the host
//!
//! A query should only wait for other queries. Host operations such as
//! acquiring a package or running a language effect happen outside the
//! engine. Make their results available through inputs. A missing input
//! can be a normal answer, invalidated when the host supplies it.
//!
//! # Cycles
//!
//! A cycle is a question whose computation, directly or through others,
//! asks for itself. It is found when it is about to close, and never
//! becomes a deadlock:
//!
//! - **On one thread,** the question asked for is already on the asking
//!   runner's stack.
//! - **Across threads,** the question asked for is being computed by
//!   another runner, which is waiting for an answer that a third is
//!   computing, and so on, until one is being computed by the asking
//!   runner. Every runner that waits records what it waits for, so before
//!   blocking, the asking runner follows those records, and finds the
//!   cycle instead of blocking.
//!
//! The questions **in the cycle** are those being computed along it: on
//! each runner it passes through, the question it entered by and every
//! question that runner computed since. Every one of them gets the answer
//! its [`Question::recover`] gives for the cycle, in place of the one its
//! computation gives, and the question whose asking closed the cycle is
//! given that answer at once. Which runner closes a cycle across threads
//! depends on timing, but which questions are in it depends only on what
//! each computation asks for. Since every question in it gets its
//! recovery answer, whoever closes it, the answers are the same on every
//! run, as the diagnostics then are. Each keeps that recovery for the rest
//! of the revision: a computation of it that is cut short, and computed
//! again, gives it too, as the question that closed the cycle already has
//! it. A recovery answer has the dependencies its computation recorded,
//! so it is recomputed as any other answer is when one of them changes.
//!
//! [`Cycle`] lists the questions in a cycle, starting, for stability,
//! with the one whose key is shown first in order. A question's recovery
//! reports the cycle if it is the first of them, or the first of its own
//! kind, so that it is reported once.
//!
//! A cycle is an error in what the program says, such as a type that is
//! defined as itself. Some things the front end works out need a fixed
//! point instead, as the names a directory shares do when two directories
//! each `export *` from the other. The engine does not iterate: such a
//! thing is one question over the whole strongly connected component,
//! which finds the component from questions that cannot cycle, and
//! iterates inside its own computation. See the plan for step 2.
//!
//! # Depth, and answers cut short
//!
//! A question that asks another computes it on the same thread's stack,
//! below its own frames, so a long chain of questions, each needing the
//! next, would take as much of the stack as all of them. The engine
//! never starts a thread to get a fresh stack. Instead each runner may
//! hold at most a total weight of questions at once, its **depth budget**
//! ([`Engine::set_max_depth`]). Each kind of question declares its
//! [`Question::WEIGHT`], in proportion to the stack its computation can
//! take: most weigh one, and a question that checks a body, whose
//! computation can take much of a thread's stack, weighs enough that only
//! a few can be computed one inside another. A runner holding nothing can
//! hold any one question, however much it weighs. So the stack a runner
//! takes is bounded by the budget whatever the program, and depth costs
//! restarts rather than stack. Asking for a question that would have to
//! be computed beyond it is **cut short**: [`Cx::ask`] gives
//! [`CutShort`] rather than an answer, the computation that asked gives
//! up by returning it, as [`Question::compute`] does with `?`, and so does
//! each computation below it on the runner's stack, by return, not by
//! unwinding.
//!
//! **An answer that is cut short is not remembered.** The budget is
//! counted on the asking runner's stack, which depends on who asked, not
//! on the program, so a remembered answer must never depend on it: an
//! answer known before its question was asked again is the same whichever
//! runner computed it. A computation that ignores [`CutShort`] and gives
//! an answer anyway is treated as cut short too. The slot of a question
//! cut short is left as it was, and a runner waiting for it computes it
//! itself, as after a panic.
//!
//! **A request asks for the far end first, then tries again.** The
//! question whose asking was cut short is recorded on the runner. When the
//! request's own question, asked by [`Engine::ask`], comes back cut short,
//! the request asks for that far end on a fresh runner, whose budget
//! starts from nothing, and then asks again, now finding the far end's
//! answer known. A chain of any length takes as many restarts as it is
//! long divided by the budget, and each answer in it is computed to the
//! end once.
//!
//! **A cycle longer than the budget** would never end that way: each far
//! end leads round to another. So a runner cut short reports the path
//! that led to its far end, the questions it was computing, and the
//! request keeps the paths of the far ends it is waiting to ask for, in
//! order: together, the questions one runner with no budget would be
//! computing. When a runner's path, or its far end, holds a question
//! already on the request's path, that question was asked for again by
//! what it asked for: a cycle, which is the questions from its first
//! place on the path to the end of the runner's path, each asking for the
//! next. The request gives each question in it its recovery for that
//! cycle, which it gets the next time it is asked for in that revision,
//! on any runner, without being computed; and starts again. A question in
//! it that another runner is computing when it is found, as one of
//! another request's can be, gets its recovery once its computation
//! ends, in place of what that gives, as a question in a cycle across
//! threads does. Which questions are in a cycle depends only on what each
//! computation asks for, so the answers are the same on every run, from
//! wherever the cycle was entered, and no runner ever holds more than its
//! budget. A recovery given without its computation records no
//! dependencies, since nothing was computed, so it is computed again in a
//! later revision rather than trusted.
//!
//! # Cancellation
//!
//! Give each reader its own [Cancellation] and acquire an [Engine::read]
//! lease. At dependency reads and [Cx::checkpoint], the computing runner
//! relinquishes unfinished work if cancelled and nobody is waiting for
//! its work. A shared producer may finish on behalf of other readers.
//! A cancelled waiter can leave while a producer continues. Only complete
//! answers can be shared. A cancelled request returns [Cancelled] even
//! when another reader can use its result. Legacy [Engine::ask] has no
//! cancellation token.
//!
//! # Panics
//!
//! The front end's computations should not panic. If one does, the answer
//! it was computing is forgotten, and each runner waiting for it is woken
//! and computes it itself, so that the panic is repeated where it can be
//! seen rather than leaving threads waiting forever.
//!
//! Use [Engine::evict] for explicit eviction. The host owns memory
//! budgets, backing-store consistency and the lifetime of the engine.

mod request;
pub use request::{Cancellation, Cancelled, Changes, Snapshot, SnapshotId};

mod cycle;
mod jobs;

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::hash_map::RandomState;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::{BuildHasher, Hash};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, RwLock};

pub use cycle::{Cycle, Participant};
pub use jobs::{Jobs, Sequential};

/// A question whose answer the engine computes once and remembers: see the
/// [crate documentation](crate#questions-answers-and-inputs). Its value is
/// its key. `E` is the environment the engine was made with.
pub trait Question<E>: Clone + Eq + Hash + fmt::Debug + Send + Sync + 'static {
    /// What it is answered with. It is cloned for each asker, so a large
    /// answer is shared behind an [`Arc`].
    type Answer: Clone + Send + Sync + 'static;

    /// Computes the answer, asking `cx` for every answer it uses. If an
    /// ask is [cut short](CutShort), it gives up by returning that.
    fn compute(&self, cx: &Cx<'_, E>) -> Result<Self::Answer, CutShort>;

    /// The answer it gets when it is in `cycle`, in place of the one its
    /// computation gives: see the [crate documentation](crate#cycles).
    fn recover(&self, cycle: &Cycle) -> Self::Answer;

    /// Whether `new`, computed again, is the same as `old`, so that what
    /// depends on it need not be computed again. Without this, every new
    /// answer counts as a change.
    fn same(old: &Self::Answer, new: &Self::Answer) -> bool {
        let _ = (old, new);
        false
    }

    /// How much of a runner's depth budget computing it takes, in
    /// proportion to the stack its computation can take: see the [crate
    /// documentation](crate#depth-and-answers-cut-short). A question
    /// whose computation can take much of a thread's stack, as checking a
    /// body does, weighs enough that only a few can be computed one inside
    /// another.
    const WEIGHT: usize = 1;
}

/// Why [`Cx::ask`] gave no answer: asking was cut short, so the
/// computation that asked must give up by returning this, and its answer
/// is not remembered. See the [crate
/// documentation](crate#depth-and-answers-cut-short).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CutShort(());

impl fmt::Display for CutShort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("asking was cut short")
    }
}

impl std::error::Error for CutShort {}

/// How much weight of questions a runner may hold at once unless
/// [`Engine::set_max_depth`] says otherwise: 128 questions of the
/// weight most have, one. See the [crate
/// documentation](crate#depth-and-answers-cut-short).
pub const MAX_DEPTH: usize = 128;

/// A question whose answer comes from outside, which can be replaced or
/// read again: see the [crate
/// documentation](crate#questions-answers-and-inputs). Its computation
/// asks for nothing.
pub trait Input<E>: Question<E> {}

/// Questions with remembered answers, in the environment `E`: see the
/// [crate documentation](crate).
pub struct Engine<E> {
    id: u64,
    env: E,
    /// The current revision, which each change to an input starts.
    revision: u64,
    /// The table of each type of question, by its type.
    tables: Mutex<HashMap<TypeId, Table>>,
    /// The same tables, copied into one part for each of several sets of
    /// threads, so that threads asking at once do not all need one lock:
    /// see [`Engine::with_table`].
    copies: Box<[Copies]>,
    /// What each runner that is waiting waits for, by the runner's number.
    waits: Mutex<HashMap<u64, Wait>>,
    /// How much weight of questions a runner may hold at once.
    max_depth: usize,
    /// How many times a request has asked for a far end first, after
    /// being cut short: see [`Engine::take_restarts`].
    restarts: AtomicUsize,
}

/// A table of questions of one type, as the engine keeps it.
type Table = Arc<dyn Any + Send + Sync>;

/// A copy of the tables, for some of the threads. Each is on a cache line
/// of its own, so that threads using different copies do not slow each
/// other.
#[repr(align(128))]
struct Copies(RwLock<HashMap<TypeId, Table>>);

/// How many copies of the tables there are.
const COPIES: usize = 16;

/// A number for each thread, which chooses its copy of the tables and
/// makes its runners' numbers unique.
fn thread_number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    thread_local! {
        static NUMBER: u64 = NEXT.fetch_add(1, Ordering::Relaxed);
    }
    NUMBER.with(|number| *number)
}

/// The number the next runner on this thread gets: the thread's number,
/// and a count of its runners, so that no two runners of any engine have
/// the same number, without threads counting together.
fn next_runner() -> u64 {
    thread_local! {
        static COUNT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }
    let count = COUNT.with(|count| {
        let next = count.get() + 1;
        count.set(next);
        next
    });
    (thread_number() << 40) | (count & ((1 << 40) - 1))
}

/// What a runner waits for.
struct Wait {
    /// The runner waiting.
    runner: Arc<Runner>,
    /// The answer it waits for, by its slot's address.
    slot: usize,
    /// The number of the runner computing it.
    owner: u64,
}

/// A chain of computations on one thread, each asking for the next.
struct Runner {
    cancel: Option<Cancellation>,
    id: u64,
    /// The questions it is computing, innermost last.
    stack: Mutex<Stack>,
    /// How much weight of questions it may hold at once.
    limit: usize,
    /// Where its asking was cut short, if it was, as a [`Cut`] of the
    /// engine's environment.
    far: Mutex<Option<Box<dyn Any + Send + Sync>>>,
}

/// The questions a runner is computing, innermost last, and what they
/// weigh together.
#[derive(Default)]
struct Stack {
    frames: Vec<Frame>,
    weight: usize,
}

/// Where a runner's asking was cut short: the question it would have had
/// to compute beyond its budget, the far end, to ask first, and the
/// questions it was computing, which led to it. See the [crate
/// documentation](crate#depth-and-answers-cut-short).
struct Cut<E> {
    far: Far<E>,
    /// The far end's slot's address, and its slot as a cycle sees it.
    at: usize,
    claimed: Arc<dyn Claimed>,
    /// The questions the runner was computing, outermost first, each by
    /// its slot's address.
    path: Vec<(usize, Arc<dyn Claimed>)>,
}

/// A far end, as the request asks for it.
type Far<E> = Arc<dyn Dependency<E>>;

/// The questions a request's runners were computing when each was cut
/// short, across its restarts, outermost first: those one runner with no
/// budget would hold. Each is by its slot's address.
#[derive(Default)]
struct Path {
    questions: Vec<(usize, Arc<dyn Claimed>)>,
    /// Where each is in `questions`.
    at: HashMap<usize, usize>,
}

impl Path {
    fn len(&self) -> usize {
        self.questions.len()
    }

    fn truncate(&mut self, len: usize) {
        for (slot, _) in self.questions.drain(len..) {
            self.at.remove(&slot);
        }
    }

    fn extend(&mut self, questions: &[(usize, Arc<dyn Claimed>)]) {
        for (slot, claimed) in questions {
            self.at.insert(*slot, self.questions.len());
            self.questions.push((*slot, claimed.clone()));
        }
    }

    /// The cycle that `cut`, the next runner's, closes, if it closes one:
    /// a question on its path, or its far end, that is on this path
    /// already is being asked for again by what it asked for. The cycle is
    /// the questions from there to the end of `cut`'s path before it, each
    /// asking for the next, and the last for the first.
    fn ring<E>(&self, cut: &Cut<E>) -> Option<Vec<Arc<dyn Claimed>>> {
        let far = (cut.at, cut.claimed.clone());
        let next = cut.path.iter().chain(std::iter::once(&far));
        for (index, (slot, _)) in next.enumerate() {
            if let Some(&start) = self.at.get(slot) {
                let before = self.questions[start..].iter();
                let after = cut.path[..index].iter();
                return Some(
                    before
                        .chain(after)
                        .map(|(_, claimed)| claimed.clone())
                        .collect(),
                );
            }
        }
        None
    }
}

/// What [`Engine::fetch`] gives: an answer, the revision it last changed
/// in, and its slot; or [`CutShort`].
type Fetched<Q, E> = Result<(<Q as Question<E>>::Answer, u64, Arc<Slot<Q, E>>), CutShort>;

/// A question a runner is computing.
struct Frame {
    /// Its slot's address.
    slot: usize,
    claimed: Arc<dyn Claimed>,
    /// Its question's [`Question::WEIGHT`].
    weight: usize,
}

/// A slot whose answer is being computed, as a cycle sees it.
trait Claimed: Send + Sync {
    /// Records that it is in `cycle`, a cycle across threads found in
    /// `revision` while it is being computed, unless it is in one already:
    /// its computation's answer is replaced by its recovery, and, as
    /// [`ring`](Self::ring) records, so is any later one in that revision,
    /// should this computation be cut short.
    fn mark(&self, cycle: &Arc<Cycle>, revision: u64);

    /// Records that it is in `cycle`, a cycle that a request found in
    /// `revision`, unless it is in one found then already, so that it is
    /// given its recovery the next time it is asked for in that revision,
    /// rather than computed, and a computation of it under way gives its
    /// recovery when it ends.
    fn ring(&self, cycle: &Arc<Cycle>, revision: u64);

    /// The lock of its state, held until what it gives is dropped.
    fn hold(&self) -> Box<dyn Held + '_>;

    /// Its question, as a cycle lists it.
    fn participant(&self) -> Participant;
}

/// A lock held: see [`Claimed::hold`].
trait Held {}

impl<T> Held for MutexGuard<'_, T> {}

/// An answer another depends on.
trait Dependency<E>: Send + Sync {
    /// Brings it up to date, for `runner`, and gives the revision it last
    /// changed in.
    fn refresh(&self, engine: &Engine<E>, runner: &Arc<Runner>) -> Result<u64, CutShort>;
}

/// How many parts each table is in: see [`Answers`].
const SHARDS: usize = 64;

/// The answers to the questions of one type, in [`SHARDS`] parts, each
/// with a lock of its own, chosen by a question's hash: so that threads
/// asking many questions of one type at once rarely need the same lock.
struct Answers<Q: Question<E>, E> {
    hasher: RandomState,
    shards: Box<[Mutex<Shard<Q, E>>]>,
}

/// A question can contain a path or a collection of names. Its slot
/// already owns the key and we already hashed it to choose a shard.
/// Keep a second map only for unequal questions with identical hashes.
struct Shard<Q: Question<E>, E> {
    primary: HashMap<u64, Arc<Slot<Q, E>>, std::hash::BuildHasherDefault<Prehashed>>,
    collisions: HashMap<Q, Arc<Slot<Q, E>>>,
}

/// The table's randomly seeded hash, used as-is for the u64 index.
#[derive(Default)]
struct Prehashed(u64);

impl std::hash::Hasher for Prehashed {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        self.0 = u64::from_ne_bytes(bytes.try_into().expect("a single u64"));
    }

    fn write_u64(&mut self, hash: u64) {
        self.0 = hash;
    }
}

impl<Q: Question<E>, E> Shard<Q, E> {
    fn get(&self, hash: u64, question: &Q) -> Option<&Arc<Slot<Q, E>>> {
        let slot = self.primary.get(&hash)?;
        if slot.key == *question {
            Some(slot)
        } else {
            self.collisions.get(question)
        }
    }
}

impl<Q: Question<E>, E> Answers<Q, E> {
    fn new() -> Self {
        Self {
            hasher: RandomState::new(),
            shards: (0..SHARDS)
                .map(|_| {
                    Mutex::new(Shard {
                        primary: HashMap::default(),
                        collisions: HashMap::new(),
                    })
                })
                .collect(),
        }
    }

    /// The part `question` is kept in.
    fn shard(&self, question: &Q) -> (u64, MutexGuard<'_, Shard<Q, E>>) {
        // Leave the low bits for the bucket and the high bits for the
        // hash table's control byte.
        let hash = self.hasher.hash_one(question);
        (hash, lock(&self.shards[(hash >> 32) as usize % SHARDS]))
    }
}

/// Where one question's answer is kept.
struct Slot<Q: Question<E>, E> {
    key: Q,
    state: Mutex<State<Q::Answer, E>>,
    /// Signaled when its answer becomes known, or is given up.
    ready: Condvar,
    /// The cycle it is in, while it is being computed, if it is in one.
    cycle: Mutex<Option<Arc<Cycle>>>,
    /// Whether a runner has waited for it since it was last released, so
    /// that releasing it need not look for waits otherwise. Set and
    /// cleared under the lock of `state`.
    waited: AtomicBool,
    /// A cycle that it is in, across threads or longer than the depth
    /// budget, and the revision it was found in, which gives it its
    /// recovery whenever it is next computed or asked for in that
    /// revision: see [`Claimed::ring`].
    ring: Mutex<Option<(Arc<Cycle>, u64)>>,
}

enum State<A, E> {
    /// Not known.
    Empty,
    /// Being computed, or checked, by the runner of this number.
    Running { runner: u64 },
    /// Known, as of a revision.
    Done(Memo<A, E>),
}

/// A remembered answer.
struct Memo<A, E> {
    answer: A,
    /// The answers it used, in the order it asked for them.
    deps: Arc<[Arc<dyn Dependency<E>>]>,
    /// The revision it was last known to be right in.
    verified: u64,
    /// The revision it last changed in.
    changed: u64,
    /// Whether it is an input to be read again.
    stale: bool,
    /// Whether it is the recovery of a question in a cycle longer than the
    /// depth budget, given without its computation, which recorded no
    /// dependencies: so it is computed again in a later revision rather
    /// than trusted.
    recovered: bool,
}

/// What a computation asks through: see [`Question::compute`].
pub struct Cx<'a, E> {
    engine: &'a Engine<E>,
    runner: &'a Arc<Runner>,
    /// The answers it has used, in order, and their slots' addresses.
    deps: RefCell<Used<E>>,
    /// Whether an ask was cut short, so that its answer is not
    /// remembered whatever the computation gives.
    cut_short: std::cell::Cell<bool>,
}

/// The answers a computation has used, in order, and their slots'
/// addresses.
type Used<E> = (Vec<Arc<dyn Dependency<E>>>, HashSet<usize>);

/// Locks `mutex`. A panic never leaves the engine's state half changed
/// while it holds a lock, so a poisoned lock is used as it is.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The address of `slot`, which identifies it while the engine lasts.
fn address<T: ?Sized>(slot: &Arc<T>) -> usize {
    Arc::as_ptr(slot).cast::<()>() as usize
}

impl<E: Send + Sync + 'static> Engine<E> {
    /// An engine with no answers yet, whose questions are asked in `env`.
    pub fn new(env: E) -> Self {
        Self {
            id: request::engine_id(),
            env,
            revision: 1,
            tables: Mutex::new(HashMap::new()),
            copies: (0..COPIES)
                .map(|_| Copies(RwLock::new(HashMap::new())))
                .collect(),
            waits: Mutex::new(HashMap::new()),
            max_depth: MAX_DEPTH,
            restarts: AtomicUsize::new(0),
        }
    }

    /// Lets each runner hold questions weighing at most `depth` at once,
    /// at least one, as [`Question::WEIGHT`] weighs them: see the [crate
    /// documentation](crate#depth-and-answers-cut-short).
    pub fn set_max_depth(&mut self, depth: usize) {
        self.max_depth = depth.max(1);
    }

    /// The environment questions are asked in.
    pub fn env(&self) -> &E {
        &self.env
    }

    /// The current revision, which each change to an input starts.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// How many times a request has been cut short, and asked for the
    /// question it was cut short at first, since this was last asked: what
    /// the depth budget costs.
    pub fn take_restarts(&self) -> usize {
        self.restarts.swap(0, Ordering::Relaxed)
    }

    /// The answer to `question`, from outside any computation: computed,
    /// on this thread, unless it is known or another thread is computing
    /// it, when this one waits for it.
    ///
    /// If asking is cut short, by the depth budget, it asks for the
    /// question it was cut short at first, then again: see the [crate
    /// documentation](crate#depth-and-answers-cut-short).
    pub fn ask<Q: Question<E>>(&self, question: &Q) -> Q::Answer {
        self.run(question, None).expect("no cancellation token")
    }

    fn run<Q: Question<E>>(
        &self,
        question: &Q,
        cancel: Option<&Cancellation>,
    ) -> Result<Q::Answer, Cancelled> {
        // The far ends to ask for before what asked for each, innermost
        // last, and the questions on the paths that led to them, in order:
        // the questions one runner with no budget would be computing.
        let mut pending: Vec<Cut<E>> = Vec::new();
        let mut path = Path::default();
        loop {
            if cancel.is_some_and(Cancellation::is_cancelled) {
                return Err(Cancelled);
            }
            let runner = self.runner(self.max_depth, cancel);
            let asked = match pending.last() {
                None => self
                    .fetch(question, &runner)
                    .map(|(answer, ..)| Some(answer)),
                Some(cut) => cut.far.refresh(self, &runner).map(|_| None),
            };
            if cancel.is_some_and(Cancellation::is_cancelled) {
                return Err(Cancelled);
            }
            match asked {
                Ok(Some(answer)) => return Ok(answer),
                Ok(None) => {
                    let cut = pending.pop().expect("a far end was asked for");
                    path.truncate(path.len() - cut.path.len());
                }
                Err(_) => {
                    self.restarts.fetch_add(1, Ordering::Relaxed);
                    let cut = lock(&runner.far)
                        .take()
                        .and_then(|cut| cut.downcast::<Cut<E>>().ok())
                        .expect("a runner cut short records where");
                    match path.ring(&cut) {
                        // A question on the path asked for again: a cycle
                        // longer than the budget. Each question in it is
                        // given its recovery, and the request starts again.
                        Some(ring) => {
                            let cycle = Arc::new(Cycle::new(
                                ring.iter().map(|claimed| claimed.participant()).collect(),
                            ));
                            // Each question's state is locked while they
                            // are marked, so that none is stored between
                            // two of them being marked: see
                            // `Claim::finish`. In the order of their
                            // slots' addresses, as any other request
                            // marking a cycle locks them; nothing else
                            // holds two slots' states at once.
                            let mut slots: Vec<(usize, &Arc<dyn Claimed>)> = ring
                                .iter()
                                .map(|claimed| (address(claimed), claimed))
                                .collect();
                            slots.sort_by_key(|(at, _)| *at);
                            slots.dedup_by_key(|(at, _)| *at);
                            let held: Vec<Box<dyn Held + '_>> =
                                slots.iter().map(|(_, claimed)| claimed.hold()).collect();
                            for claimed in &ring {
                                claimed.ring(&cycle, self.revision);
                            }
                            drop(held);
                            pending.clear();
                            path = Path::default();
                        }
                        None => {
                            path.extend(&cut.path);
                            pending.push(*cut);
                        }
                    }
                }
            }
        }
    }

    /// The answers to `questions`, in order, each asked as a job that
    /// `jobs` runs: see the [crate documentation](crate#threads).
    ///
    /// # Panics
    ///
    /// If `jobs` does not run every job, or a job panics.
    pub fn ask_all<Q: Question<E>>(&self, jobs: &dyn Jobs, questions: &[Q]) -> Vec<Q::Answer> {
        let answers: Vec<OnceLock<Q::Answer>> = questions.iter().map(|_| OnceLock::new()).collect();
        jobs.run(questions.len(), &|index| {
            let _ = answers[index].set(self.ask(&questions[index]));
        });
        answers
            .into_iter()
            .map(|answer| answer.into_inner().expect("the host runs every job"))
            .collect()
    }

    /// Replaces the answer to the input `question` with `answer`, starting
    /// a new revision.
    pub fn set<Q: Input<E>>(&mut self, question: &Q, answer: Q::Answer) {
        self.revision += 1;
        let slot = self.slot(question);
        let mut state = lock(&slot.state);
        let changed = match &*state {
            State::Done(old) if Q::same(&old.answer, &answer) => old.changed,
            _ => self.revision,
        };
        *state = State::Done(Memo {
            answer,
            deps: Arc::new([]),
            verified: self.revision,
            changed,
            stale: false,
            recovered: false,
        });
    }

    /// Releases a cached answer, including its dependencies, immediately.
    /// A dependent keeps the slot and refreshes it by key as usual. Since
    /// there is no old answer to compare with, this also makes dependents
    /// recompute on their next use. Prefer [`Self::invalidate`] for inputs
    /// which are likely to be read again with the same contents.
    pub fn evict<Q: Question<E>>(&mut self, question: &Q) {
        self.revision += 1;
        self.with_table(|table: &Answers<Q, E>| {
            let (hash, shard) = table.shard(question);
            if let Some(slot) = shard.get(hash, question) {
                *lock(&slot.state) = State::Empty;
            }
        });
    }

    /// Forgets the answer to the input `question`, so that it is read again
    /// the next time it is needed, starting a new revision. What depends on
    /// it is computed again only if it reads differently.
    pub fn invalidate<Q: Input<E>>(&mut self, question: &Q) {
        self.revision += 1;
        let slot = self.slot(question);
        if let State::Done(memo) = &mut *lock(&slot.state) {
            memo.stale = true;
        }
    }

    /// Forgets the answer to every input of type `Q`, as
    /// [`invalidate`](Self::invalidate) does: for when anything it reads
    /// may have changed.
    pub fn invalidate_all<Q: Input<E>>(&mut self) {
        self.revision += 1;
        self.with_table(|table: &Answers<Q, E>| {
            for shard in &table.shards {
                let shard = lock(shard);
                for slot in shard.primary.values().chain(shard.collisions.values()) {
                    if let State::Done(memo) = &mut *lock(&slot.state) {
                        memo.stale = true;
                    }
                }
            }
        });
    }

    /// A new runner, for a question asked from outside the engine, which
    /// may hold `limit` questions at once.
    fn runner(&self, limit: usize, cancel: Option<&Cancellation>) -> Arc<Runner> {
        Arc::new(Runner {
            id: next_runner(),
            cancel: cancel.cloned(),
            stack: Mutex::new(Stack::default()),
            limit,
            far: Mutex::new(None),
        })
    }

    /// What `use_table` gives, from the table of questions of type `Q`,
    /// made if there is none yet.
    ///
    /// The table is found in this thread's copy of the tables, which is
    /// shared with few others, and borrowed, not shared, so that threads
    /// asking at once do not all take one lock or count references to
    /// one table. A copy is given a table the first time one of its
    /// threads needs it.
    fn with_table<Q: Question<E>, T>(&self, use_table: impl FnOnce(&Answers<Q, E>) -> T) -> T {
        fn downcast<Q: Question<E>, E: Send + Sync + 'static>(table: &Table) -> &Answers<Q, E> {
            table
                .downcast_ref()
                .unwrap_or_else(|| unreachable!("a table is kept under its question's type"))
        }
        let id = TypeId::of::<Q>();
        let copy = &self.copies[thread_number() as usize % COPIES].0;
        {
            let tables = copy.read().unwrap_or_else(PoisonError::into_inner);
            if let Some(table) = tables.get(&id) {
                return use_table(downcast::<Q, E>(table));
            }
        }
        let table = lock(&self.tables)
            .entry(id)
            .or_insert_with(|| Arc::new(Answers::<Q, E>::new()))
            .clone();
        let mut tables = copy.write().unwrap_or_else(PoisonError::into_inner);
        use_table(downcast::<Q, E>(tables.entry(id).or_insert(table)))
    }

    /// The slot of `question`.
    fn slot<Q: Question<E>>(&self, question: &Q) -> Arc<Slot<Q, E>> {
        self.with_table(|table: &Answers<Q, E>| {
            let (hash, mut slots) = table.shard(question);
            if let Some(slot) = slots.get(hash, question) {
                return slot.clone();
            }
            let slot = Arc::new(Slot {
                key: question.clone(),
                state: Mutex::new(State::Empty),
                ready: Condvar::new(),
                cycle: Mutex::new(None),
                waited: AtomicBool::new(false),
                ring: Mutex::new(None),
            });
            if let std::collections::hash_map::Entry::Vacant(entry) = slots.primary.entry(hash) {
                entry.insert(slot.clone());
            } else {
                slots.collisions.insert(question.clone(), slot.clone());
            }
            slot
        })
    }

    // A cancelled producer may still be serving another reader.
    fn should_stop(&self, runner: &Runner) -> bool {
        runner
            .cancel
            .as_ref()
            .is_some_and(Cancellation::is_cancelled)
            && !lock(&self.waits)
                .values()
                .any(|wait| wait.owner == runner.id)
    }

    /// The answer to `question`, for `runner`, up to date, with the
    /// revision it last changed in, and its slot; or [`CutShort`], with
    /// where recorded on `runner`, if computing it, or anything it asks
    /// for, would go beyond the runner's budget.
    fn fetch<Q: Question<E>>(&self, question: &Q, runner: &Arc<Runner>) -> Fetched<Q, E> {
        let slot = self.slot(question);
        let at = address(&slot);
        // Whether the runner cannot hold this question too, looked at only
        // when it would be computed, so that asking for a known answer
        // takes no more locks. The lock of a slot's state is taken before a
        // runner's stack's, as when waiting. A runner holding nothing can
        // hold any one question, however much it weighs.
        let full = || {
            let stack = lock(&runner.stack);
            !stack.frames.is_empty() && stack.weight + Q::WEIGHT > runner.limit
        };
        let mut state = lock(&slot.state);
        let old = loop {
            if self.should_stop(runner) {
                // A cancelled waiter can leave before the slot is released.
                lock(&self.waits).remove(&runner.id);
                return Err(CutShort(()));
            }
            match &*state {
                State::Done(memo) if !memo.stale && memo.verified == self.revision => {
                    let (answer, changed) = (memo.answer.clone(), memo.changed);
                    drop(state);
                    return Ok((answer, changed, slot));
                }
                State::Running { runner: owner } => {
                    slot.waited.store(true, Ordering::Relaxed);
                    if let Some(cycle) = self.wait_or_cycle(runner, *owner, at) {
                        drop(state);
                        // It changed as far as anything checking it can
                        // tell, so that a question in a cycle is always
                        // computed again rather than trusted.
                        return Ok((question.recover(&cycle), self.revision, slot));
                    }
                    // Bound cancellation latency even if the producer is
                    // inside a foreign call. Ordinary requests never poll.
                    state = if runner.cancel.is_some() {
                        slot.ready
                            .wait_timeout(state, std::time::Duration::from_millis(5))
                            .unwrap_or_else(PoisonError::into_inner)
                            .0
                    } else {
                        slot.ready
                            .wait(state)
                            .unwrap_or_else(PoisonError::into_inner)
                    };
                }
                // In a cycle longer than the budget, which a request found:
                // given its recovery rather than computed, on any runner.
                State::Empty | State::Done(_) if let Some(cycle) = slot.in_ring(self.revision) => {
                    let answer = question.recover(&cycle);
                    *state = State::Done(Memo {
                        answer: answer.clone(),
                        deps: Arc::new([]),
                        verified: self.revision,
                        changed: self.revision,
                        stale: false,
                        recovered: true,
                    });
                    drop(state);
                    return Ok((answer, self.revision, slot));
                }
                State::Empty | State::Done(_) if full() => {
                    drop(state);
                    let path = lock(&runner.stack)
                        .frames
                        .iter()
                        .map(|frame| (frame.slot, frame.claimed.clone()))
                        .collect();
                    let cut = Cut::<E> {
                        far: slot.clone(),
                        at,
                        claimed: slot,
                        path,
                    };
                    lock(&runner.far).get_or_insert_with(|| Box::new(cut));
                    return Err(CutShort(()));
                }
                State::Empty | State::Done(_) => {
                    let claimed = State::Running { runner: runner.id };
                    match std::mem::replace(&mut *state, claimed) {
                        State::Done(memo) => break Some(memo),
                        _ => break None,
                    }
                }
            }
        };
        drop(state);
        let claim = Claim::new(self, &slot, runner);
        match self.settle(&slot, &old, runner) {
            Ok(memo) => {
                let (answer, changed) = claim.finish(memo);
                Ok((answer, changed, slot))
            }
            Err(cut) => {
                claim.abandon(old);
                Err(cut)
            }
        }
    }

    /// The answer of `slot`, which `runner` has claimed, brought up to date
    /// from `old`, the answer it had, if any: checked, or computed again.
    fn settle<Q: Question<E>>(
        &self,
        slot: &Arc<Slot<Q, E>>,
        old: &Option<Memo<Q::Answer, E>>,
        runner: &Arc<Runner>,
    ) -> Result<Memo<Q::Answer, E>, CutShort> {
        if let Some(old) = old
            && !old.stale
            && !old.recovered
            && self.unchanged(old, runner)?
            && lock(&slot.cycle).is_none()
        {
            let old = old.clone_memo();
            return Ok(Memo {
                verified: self.revision,
                ..old
            });
        }
        let cx = Cx {
            engine: self,
            runner,
            deps: RefCell::new((Vec::new(), HashSet::new())),
            cut_short: std::cell::Cell::new(false),
        };
        let computed = slot.key.compute(&cx);
        let mut answer = match computed {
            Ok(answer) if !cx.cut_short.get() && !self.should_stop(runner) => answer,
            _ => return Err(CutShort(())),
        };
        if let Some(cycle) = lock(&slot.cycle).take() {
            answer = slot.key.recover(&cycle);
        }
        let changed = match old {
            Some(old) if Q::same(&old.answer, &answer) => old.changed,
            _ => self.revision,
        };
        Ok(Memo {
            answer,
            deps: cx.deps.into_inner().0.into(),
            verified: self.revision,
            changed,
            stale: false,
            recovered: false,
        })
    }

    /// Whether every answer `old` used is unchanged since it was last
    /// known to be right, each brought up to date, for `runner`, in turn,
    /// until one has changed.
    fn unchanged<A>(&self, old: &Memo<A, E>, runner: &Arc<Runner>) -> Result<bool, CutShort> {
        for dep in old.deps.iter() {
            if dep.refresh(self, runner)? > old.verified {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Records that `runner` waits for the answer of the slot at `at`,
    /// which the runner numbered `owner` is computing, unless that would
    /// close a cycle; if it would, marks the questions in it, and gives
    /// it. See the [crate documentation](crate#cycles).
    fn wait_or_cycle(&self, runner: &Arc<Runner>, owner: u64, at: usize) -> Option<Arc<Cycle>> {
        let mut waits = lock(&self.waits);
        // Each runner the wait would pass through, with the slot it is
        // entered by.
        let mut path: Vec<(Arc<Runner>, usize)> = Vec::new();
        let (mut through, mut entry) = (owner, at);
        loop {
            if through == runner.id {
                path.push((runner.clone(), entry));
                break;
            }
            let Some(wait) = waits.get(&through) else {
                waits.insert(
                    runner.id,
                    Wait {
                        runner: runner.clone(),
                        slot: at,
                        owner,
                    },
                );
                return None;
            };
            path.push((wait.runner.clone(), entry));
            (through, entry) = (wait.owner, wait.slot);
        }
        // Every runner on the path but this one is waiting, so its stack
        // stays as it is while the waits are locked.
        let mut claimed: Vec<Arc<dyn Claimed>> = Vec::new();
        for (on, entry) in &path {
            let stack = lock(&on.stack);
            let start = stack
                .frames
                .iter()
                .rposition(|frame| frame.slot == *entry)
                .expect("a runner computing a slot has it on its stack");
            claimed.extend(
                stack.frames[start..]
                    .iter()
                    .map(|frame| frame.claimed.clone()),
            );
        }
        let cycle = Arc::new(Cycle::new(
            claimed
                .iter()
                .map(|claimed| claimed.participant())
                .collect(),
        ));
        for claimed in &claimed {
            claimed.mark(&cycle, self.revision);
        }
        Some(cycle)
    }

    /// Wakes every runner waiting for the slot at `at`, having recorded
    /// that it no longer waits. The lock of the slot's state is held.
    fn release<Q: Question<E>>(&self, slot: &Slot<Q, E>, at: usize) {
        if slot.waited.swap(false, Ordering::Relaxed) {
            lock(&self.waits).retain(|_, wait| wait.slot != at);
            slot.ready.notify_all();
        }
    }
}

impl<A: Clone, E> Memo<A, E> {
    fn clone_memo(&self) -> Self {
        Self {
            answer: self.answer.clone(),
            deps: self.deps.clone(),
            verified: self.verified,
            changed: self.changed,
            stale: self.stale,
            recovered: self.recovered,
        }
    }
}

/// A slot a runner has claimed, on its stack while it is computed. If the
/// computation panics, dropping the claim gives the slot up.
struct Claim<'a, Q: Question<E>, E: Send + Sync + 'static> {
    engine: &'a Engine<E>,
    slot: &'a Arc<Slot<Q, E>>,
    runner: &'a Arc<Runner>,
    finished: bool,
}

impl<'a, Q: Question<E>, E: Send + Sync + 'static> Claim<'a, Q, E> {
    fn new(engine: &'a Engine<E>, slot: &'a Arc<Slot<Q, E>>, runner: &'a Arc<Runner>) -> Self {
        let mut stack = lock(&runner.stack);
        stack.frames.push(Frame {
            slot: address(slot),
            claimed: slot.clone(),
            weight: Q::WEIGHT,
        });
        stack.weight += Q::WEIGHT;
        drop(stack);
        Self {
            engine,
            slot,
            runner,
            finished: false,
        }
    }

    /// Makes `memo` the slot's answer, and wakes those waiting for it;
    /// gives the answer, and the revision it last changed in. If a cycle
    /// the slot is in was found while it was being computed, by a request
    /// on another thread, the answer is its recovery instead. That is
    /// looked at under the lock of its state, which a request holds while
    /// it marks the questions of a cycle, so that a cycle is found either
    /// before the answer is stored, and replaces it, or after, when no
    /// question in it has an answer computed without a recovery.
    fn finish(mut self, mut memo: Memo<Q::Answer, E>) -> (Q::Answer, u64) {
        let mut state = lock(&self.slot.state);
        if let Some(cycle) = self.slot.in_ring(self.engine.revision) {
            memo.answer = self.slot.key.recover(&cycle);
            memo.changed = self.engine.revision;
        }
        let given = (memo.answer.clone(), memo.changed);
        *state = State::Done(memo);
        self.engine.release(self.slot, address(self.slot));
        drop(state);
        self.finished = true;
        given
    }

    /// Gives the slot up, cut short, with `old`, the answer it had, if
    /// any, as it was, and wakes those waiting for it, who compute it
    /// themselves.
    fn abandon(mut self, old: Option<Memo<Q::Answer, E>>) {
        let mut state = lock(&self.slot.state);
        *state = old.map_or(State::Empty, State::Done);
        lock(&self.slot.cycle).take();
        self.engine.release(self.slot, address(self.slot));
        drop(state);
        self.finished = true;
    }
}

impl<Q: Question<E>, E: Send + Sync + 'static> Drop for Claim<'_, Q, E> {
    fn drop(&mut self) {
        let mut stack = lock(&self.runner.stack);
        if let Some(frame) = stack.frames.pop() {
            stack.weight -= frame.weight;
        }
        drop(stack);
        if !self.finished {
            let mut state = lock(&self.slot.state);
            *state = State::Empty;
            lock(&self.slot.cycle).take();
            self.engine.release(self.slot, address(self.slot));
            drop(state);
        }
    }
}

impl<Q: Question<E>, E: Send + Sync + 'static> Claimed for Slot<Q, E> {
    fn mark(&self, cycle: &Arc<Cycle>, revision: u64) {
        lock(&self.cycle).get_or_insert_with(|| cycle.clone());
        self.ring(cycle, revision);
    }

    fn ring(&self, cycle: &Arc<Cycle>, revision: u64) {
        let mut ring = lock(&self.ring);
        if !matches!(&*ring, Some((_, found)) if *found == revision) {
            *ring = Some((cycle.clone(), revision));
        }
    }

    fn hold(&self) -> Box<dyn Held + '_> {
        Box::new(lock(&self.state))
    }

    fn participant(&self) -> Participant {
        Participant::new(&self.key)
    }
}

impl<Q: Question<E>, E> Slot<Q, E> {
    /// The cycle a request found it in, in `revision`, if one did: see
    /// [`Claimed::ring`].
    fn in_ring(&self, revision: u64) -> Option<Arc<Cycle>> {
        match &*lock(&self.ring) {
            Some((cycle, found)) if *found == revision => Some(cycle.clone()),
            _ => None,
        }
    }
}

impl<Q: Question<E>, E: Send + Sync + 'static> Dependency<E> for Slot<Q, E> {
    fn refresh(&self, engine: &Engine<E>, runner: &Arc<Runner>) -> Result<u64, CutShort> {
        engine
            .fetch(&self.key, runner)
            .map(|(_, changed, _)| changed)
    }
}

impl<E: Send + Sync + 'static> Cx<'_, E> {
    /// A cooperative cancellation point for long loops without reads.
    /// Propagate the error with `?`. Even a caller swallowing it cannot
    /// commit a partial answer.
    pub fn checkpoint(&self) -> Result<(), CutShort> {
        if self.cut_short.get() || self.engine.should_stop(self.runner) {
            self.cut_short.set(true);
            Err(CutShort(()))
        } else {
            Ok(())
        }
    }

    /// The answer to `question`, recorded as used by the computation; or
    /// [`CutShort`], which the computation must give up by returning.
    pub fn ask<Q: Question<E>>(&self, question: &Q) -> Result<Q::Answer, CutShort> {
        let (answer, _, slot) = self.engine.fetch(question, self.runner).inspect_err(|_| {
            self.cut_short.set(true);
        })?;
        let mut deps = self.deps.borrow_mut();
        if deps.1.insert(address(&slot)) {
            deps.0.push(slot);
        }
        Ok(answer)
    }

    /// The environment the engine was made with.
    pub fn env(&self) -> &E {
        &self.engine.env
    }
}
