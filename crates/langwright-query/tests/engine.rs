//! The engine's guarantees, with questions made up for the purpose.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::thread;
use std::time::Duration;

use langwright_query::{CutShort, Cx, Cycle, Engine, Input, Jobs, Question, Sequential};

/// What the questions here are asked in: the outside world inputs read,
/// and a count of computations.
#[derive(Default)]
struct World {
    /// The text of each input, as the outside world has it.
    texts: Mutex<HashMap<&'static str, String>>,
    /// How many times each question was computed, by its key as shown.
    computed: Mutex<HashMap<String, usize>>,
    /// A barrier the questions that meet at one wait at.
    barrier: Option<Barrier>,
    /// How many times a question that panics has been computed.
    attempts: AtomicUsize,
}

impl World {
    fn count(&self, key: impl std::fmt::Debug) {
        *self
            .computed
            .lock()
            .unwrap()
            .entry(format!("{key:?}"))
            .or_default() += 1;
    }

    fn computed(&self, key: impl std::fmt::Debug) -> usize {
        self.computed
            .lock()
            .unwrap()
            .get(&format!("{key:?}"))
            .copied()
            .unwrap_or(0)
    }
}

/// An input: the text of a name.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Text(&'static str);

impl Question<World> for Text {
    type Answer = Arc<str>;

    fn compute(&self, cx: &Cx<'_, World>) -> Result<Arc<str>, CutShort> {
        cx.env().count(self);
        Ok(cx
            .env()
            .texts
            .lock()
            .unwrap()
            .get(self.0)
            .cloned()
            .unwrap_or_default()
            .into())
    }

    fn recover(&self, _: &Cycle) -> Arc<str> {
        unreachable!("an input asks for nothing")
    }

    fn same(old: &Arc<str>, new: &Arc<str>) -> bool {
        old == new
    }
}

impl Input<World> for Text {}

/// The length of a name's text.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Length(&'static str);

impl Question<World> for Length {
    type Answer = usize;

    fn compute(&self, cx: &Cx<'_, World>) -> Result<usize, CutShort> {
        cx.env().count(self);
        Ok(cx.ask(&Text(self.0))?.len())
    }

    fn recover(&self, _: &Cycle) -> usize {
        0
    }

    fn same(old: &usize, new: &usize) -> bool {
        old == new
    }
}

/// Twice a name's length.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Twice(&'static str);

impl Question<World> for Twice {
    type Answer = usize;

    fn compute(&self, cx: &Cx<'_, World>) -> Result<usize, CutShort> {
        cx.env().count(self);
        Ok(cx.ask(&Length(self.0))? * 2)
    }

    fn recover(&self, _: &Cycle) -> usize {
        0
    }
}

/// The sum over a name's text, where each word is the name of another
/// whose sum is added, and anything else counts as 1. A name that leads
/// back to itself is a cycle, whose sum is `-1`, with the cycle shown.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Sum(&'static str);

impl Question<World> for Sum {
    type Answer = (i64, Option<String>);

    fn compute(&self, cx: &Cx<'_, World>) -> Result<(i64, Option<String>), CutShort> {
        cx.env().count(self);
        if let Some(barrier) = &cx.env().barrier {
            barrier.wait();
        }
        let text = cx.ask(&Text(self.0))?;
        let mut sum = 0;
        for word in text.split_whitespace() {
            sum += match word.parse::<i64>() {
                Ok(number) => number,
                Err(_) => cx.ask(&Sum(word.to_owned().leak()))?.0,
            };
        }
        Ok((sum, None))
    }

    fn recover(&self, cycle: &Cycle) -> (i64, Option<String>) {
        (-1, Some(cycle.to_string()))
    }
}

fn world(texts: &[(&'static str, &str)]) -> World {
    World {
        texts: Mutex::new(
            texts
                .iter()
                .map(|(name, text)| (*name, (*text).to_owned()))
                .collect(),
        ),
        ..World::default()
    }
}

#[test]
fn an_answer_is_computed_once_and_remembered() {
    let engine = Engine::new(world(&[("a", "hello")]));
    assert_eq!(engine.ask(&Twice("a")), 10);
    assert_eq!(engine.ask(&Twice("a")), 10);
    assert_eq!(engine.ask(&Length("a")), 5);
    assert_eq!(engine.env().computed(Twice("a")), 1);
    assert_eq!(engine.env().computed(Length("a")), 1);
    assert_eq!(engine.env().computed(Text("a")), 1);
}

/// A question that takes a while, so that others ask for it meanwhile.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Slow;

impl Question<World> for Slow {
    type Answer = u32;

    fn compute(&self, cx: &Cx<'_, World>) -> Result<u32, CutShort> {
        cx.env().count(self);
        thread::sleep(Duration::from_millis(50));
        Ok(42)
    }

    fn recover(&self, _: &Cycle) -> u32 {
        0
    }
}

#[test]
fn threads_that_need_an_answer_being_computed_wait_for_it() {
    let engine = Engine::new(World::default());
    let answers: Vec<u32> = thread::scope(|scope| {
        let handles: Vec<_> = (0..8).map(|_| scope.spawn(|| engine.ask(&Slow))).collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect()
    });
    assert_eq!(answers, vec![42; 8]);
    assert_eq!(engine.env().computed(Slow), 1);
}

#[test]
fn a_cycle_on_one_thread_gives_each_question_in_it_its_recovery() {
    let engine = Engine::new(world(&[
        ("a", "1 b"),
        ("b", "2 c"),
        ("c", "a"),
        ("d", "4 a"),
    ]));
    let (sum, cycle) = engine.ask(&Sum("d"));
    // `d` is not in the cycle: it adds `a`'s recovery to its own.
    assert_eq!((sum, cycle), (3, None));
    for name in ["a", "b", "c"] {
        let (sum, cycle) = engine.ask(&Sum(name));
        assert_eq!(sum, -1, "{name}");
        assert_eq!(
            cycle.as_deref(),
            Some(r#"Sum("a") -> Sum("b") -> Sum("c") -> Sum("a")"#)
        );
    }
}

#[test]
fn a_cycle_across_two_threads_is_found_rather_than_deadlocking() {
    for _ in 0..50 {
        let mut world = world(&[("a", "1 b"), ("b", "2 a")]);
        // Each thread claims its question before either asks for the
        // other's, so that each waits for the other.
        world.barrier = Some(Barrier::new(2));
        let engine = Engine::new(world);
        let (a, b) = thread::scope(|scope| {
            let a = scope.spawn(|| engine.ask(&Sum("a")));
            let b = scope.spawn(|| engine.ask(&Sum("b")));
            (a.join().unwrap(), b.join().unwrap())
        });
        // Whichever thread found it, both get their recovery, and the
        // cycle is shown the same way.
        let shown = Some(r#"Sum("a") -> Sum("b") -> Sum("a")"#.to_owned());
        assert_eq!(a, (-1, shown.clone()));
        assert_eq!(b, (-1, shown));
    }
}

#[test]
fn a_changed_input_recomputes_only_what_depends_on_it() {
    let mut engine = Engine::new(world(&[("a", "hello"), ("b", "hi")]));
    assert_eq!(engine.ask(&Twice("a")), 10);
    assert_eq!(engine.ask(&Twice("b")), 4);
    engine.set(&Text("b"), "hey".into());
    assert_eq!(engine.ask(&Twice("a")), 10);
    assert_eq!(engine.ask(&Twice("b")), 6);
    assert_eq!(engine.env().computed(Twice("a")), 1);
    assert_eq!(engine.env().computed(Length("a")), 1);
    assert_eq!(engine.env().computed(Twice("b")), 2);
    // Set, not read again.
    assert_eq!(engine.env().computed(Text("b")), 1);
}

#[test]
fn an_answer_that_comes_out_the_same_does_not_recompute_what_uses_it() {
    let mut engine = Engine::new(world(&[("a", "hello")]));
    assert_eq!(engine.ask(&Twice("a")), 10);
    engine.set(&Text("a"), "world".into());
    assert_eq!(engine.ask(&Twice("a")), 10);
    // The length was computed again, and came out the same, so the
    // answer that uses it is still right.
    assert_eq!(engine.env().computed(Length("a")), 2);
    assert_eq!(engine.env().computed(Twice("a")), 1);
}

#[test]
fn questions_with_the_same_hash_keep_independent_answers() {
    #[derive(Clone, PartialEq, Eq, Debug)]
    struct Colliding(u32);

    impl std::hash::Hash for Colliding {
        fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
            state.write_u8(1);
        }
    }

    impl Question<()> for Colliding {
        type Answer = u32;

        fn compute(&self, _: &Cx<'_, ()>) -> Result<u32, CutShort> {
            Ok(self.0)
        }

        fn recover(&self, _: &Cycle) -> u32 {
            unreachable!("an input asks for nothing")
        }
    }

    impl Input<()> for Colliding {}

    let mut engine = Engine::new(());
    // The first question and the overflow table have the same lifetime.
    for i in 0..50 {
        engine.set(&Colliding(i), i + 100);
    }
    engine.evict(&Colliding(99));
    engine.evict(&Colliding(0));
    engine.evict(&Colliding(1));
    engine.invalidate(&Colliding(2));
    for i in (0..50).rev() {
        assert_eq!(engine.ask(&Colliding(i)), if i < 3 { i } else { i + 100 });
    }
    engine.set(&Colliding(0), 100);
    engine.invalidate_all::<Colliding>();
    for i in 0..50 {
        assert_eq!(engine.ask(&Colliding(i)), i);
    }
}

#[test]
fn evicting_a_derived_answer_refreshes_its_dependents() {
    let mut engine = Engine::new(world(&[("a", "hello")]));
    assert_eq!(engine.ask(&Twice("a")), 10);
    engine.evict(&Length("a"));
    assert_eq!(engine.ask(&Twice("a")), 10);
    assert_eq!(engine.env().computed(Length("a")), 2);
    assert_eq!(engine.env().computed(Twice("a")), 2);
    engine.set(&Text("a"), "a".into());
    assert_eq!(engine.ask(&Twice("a")), 2);
}

#[test]
fn an_invalidated_input_is_read_again_when_next_needed() {
    let mut engine = Engine::new(world(&[("a", "hello")]));
    assert_eq!(engine.ask(&Twice("a")), 10);
    engine
        .env()
        .texts
        .lock()
        .unwrap()
        .insert("a", "hello!".into());
    // Until it is invalidated, the answer read is kept.
    assert_eq!(engine.ask(&Twice("a")), 10);
    engine.invalidate(&Text("a"));
    assert_eq!(engine.env().computed(Text("a")), 1);
    assert_eq!(engine.ask(&Twice("a")), 12);
    assert_eq!(engine.env().computed(Text("a")), 2);
    // Read again, and the same: nothing that uses it is computed again.
    engine.invalidate_all::<Text>();
    assert_eq!(engine.ask(&Twice("a")), 12);
    assert_eq!(engine.env().computed(Text("a")), 3);
    assert_eq!(engine.env().computed(Length("a")), 2);
}

#[test]
fn a_cycle_is_found_again_after_a_change() {
    let mut engine = Engine::new(world(&[("a", "1 b"), ("b", "2 a"), ("c", "5")]));
    assert_eq!(engine.ask(&Sum("a")).0, -1);
    engine.set(&Text("c"), "6".into());
    assert_eq!(engine.ask(&Sum("a")).0, -1);
    engine.set(&Text("b"), "2".into());
    assert_eq!(engine.ask(&Sum("a")), (3, None));
}

/// A question that panics the first time it is computed.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Flaky;

impl Question<World> for Flaky {
    type Answer = u32;

    fn compute(&self, cx: &Cx<'_, World>) -> Result<u32, CutShort> {
        let attempt = cx.env().attempts.fetch_add(1, Ordering::SeqCst);
        if attempt == 0 {
            // The first caller owns the question. Let the second ask
            // now, giving it time to enter the wait before we unwind.
            cx.env().barrier.as_ref().unwrap().wait();
            thread::sleep(Duration::from_millis(50));
            panic!("the first attempt fails");
        }
        Ok(7)
    }

    fn recover(&self, _: &Cycle) -> u32 {
        0
    }
}

#[test]
fn a_computation_that_panics_does_not_leave_others_waiting() {
    let engine = Engine::new(World {
        barrier: Some(Barrier::new(2)),
        ..World::default()
    });
    let (first, second) = thread::scope(|scope| {
        let first = scope.spawn(|| engine.ask(&Flaky));
        engine.env().barrier.as_ref().unwrap().wait();
        let second = engine.ask(&Flaky);
        (first.join(), second)
    });
    assert!(first.is_err());
    assert_eq!(second, 7);
    assert_eq!(engine.ask(&Flaky), 7);
    assert_eq!(engine.env().attempts.load(Ordering::SeqCst), 2);
}

/// Jobs run on threads of the test's own, as a host's would be.
struct Threads(usize);

impl Jobs for Threads {
    fn run(&self, count: usize, job: &(dyn Fn(usize) + Sync)) {
        let next = AtomicUsize::new(0);
        thread::scope(|scope| {
            for _ in 0..self.0 {
                scope.spawn(|| {
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= count {
                            break;
                        }
                        job(index);
                    }
                });
            }
        });
    }
}

#[test]
fn many_answers_are_computed_as_a_host_runs_jobs() {
    let names: Vec<&'static str> = (0..200).map(|index| &*format!("n{index}").leak()).collect();
    let texts: Vec<(&'static str, String)> = names
        .iter()
        .map(|name| (*name, "x".repeat(name.len())))
        .collect();
    let world = World {
        texts: Mutex::new(texts.iter().cloned().collect()),
        ..World::default()
    };
    let engine = Engine::new(world);
    let questions: Vec<Twice> = names.iter().map(|name| Twice(name)).collect();
    let parallel = engine.ask_all(&Threads(8), &questions);
    let sequential = engine.ask_all(&Sequential, &questions);
    let expected: Vec<usize> = names.iter().map(|name| name.len() * 2).collect();
    assert_eq!(parallel, expected);
    assert_eq!(sequential, expected);
    for name in &names {
        assert_eq!(engine.env().computed(Twice(name)), 1);
    }
}

#[test]
fn a_cycle_through_three_threads_is_found_whichever_closes_it() {
    for _ in 0..50 {
        let mut world = world(&[("a", "1 b"), ("b", "2 c"), ("c", "3 a")]);
        world.barrier = Some(Barrier::new(3));
        let engine = Engine::new(world);
        let sums = thread::scope(|scope| {
            let handles: Vec<_> = ["a", "b", "c"]
                .into_iter()
                .map(|name| {
                    let engine = &engine;
                    scope.spawn(move || engine.ask(&Sum(name)))
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .collect::<Vec<_>>()
        });
        let shown = Some(r#"Sum("a") -> Sum("b") -> Sum("c") -> Sum("a")"#.to_owned());
        assert_eq!(sums, vec![(-1, shown.clone()); 3]);
    }
}

/// The length of a chain of questions: `Chain(n)` asks for `Chain(n - 1)`,
/// down to `Chain(0)`. It counts itself only once it has its answer, so
/// that a computation cut short is not counted.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Chain(u32);

impl Question<World> for Chain {
    type Answer = u32;

    fn compute(&self, cx: &Cx<'_, World>) -> Result<u32, CutShort> {
        let below = match self.0 {
            0 => 0,
            n => cx.ask(&Chain(n - 1))? + 1,
        };
        cx.env().count(self);
        Ok(below)
    }

    fn recover(&self, _: &Cycle) -> u32 {
        unreachable!("a chain ends")
    }
}

#[test]
fn a_chain_deeper_than_the_budget_is_answered_from_its_far_end() {
    let mut engine = Engine::new(World::default());
    engine.set_max_depth(4);
    assert_eq!(engine.ask(&Chain(50)), 50);
    // Each answer was finished once, though those cut short were begun
    // more than once.
    for n in 0..=50 {
        assert_eq!(engine.env().computed(Chain(n)), 1, "{n}");
    }
}

#[test]
fn chains_deeper_than_the_budget_are_answered_on_many_threads() {
    for _ in 0..20 {
        let mut engine = Engine::new(World::default());
        engine.set_max_depth(3);
        let questions: Vec<Chain> = (0..40).map(|n| Chain(n * 5)).collect();
        let answers = engine.ask_all(&Threads(8), &questions);
        assert_eq!(answers, (0..40).map(|n| n * 5).collect::<Vec<_>>());
        for n in 0..=195 {
            assert_eq!(engine.env().computed(Chain(n)), 1, "{n}");
        }
    }
}

/// A question that ignores being cut short, and gives an answer anyway.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Stubborn(u32);

impl Question<World> for Stubborn {
    type Answer = u32;

    fn compute(&self, cx: &Cx<'_, World>) -> Result<u32, CutShort> {
        Ok(cx.ask(&Chain(self.0)).unwrap_or(999))
    }

    fn recover(&self, _: &Cycle) -> u32 {
        unreachable!("a chain ends")
    }
}

#[test]
fn an_answer_given_after_being_cut_short_is_not_remembered() {
    let mut engine = Engine::new(World::default());
    engine.set_max_depth(3);
    assert_eq!(engine.ask(&Stubborn(20)), 20);
}

/// A ring of questions: `Ring(n)` asks for the next, and the last for the
/// first, a cycle as long as the ring.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Ring(u32);

const RING: u32 = 11;

impl Question<World> for Ring {
    type Answer = String;

    fn compute(&self, cx: &Cx<'_, World>) -> Result<String, CutShort> {
        cx.ask(&Ring((self.0 + 1) % RING))
    }

    fn recover(&self, cycle: &Cycle) -> String {
        cycle.to_string()
    }
}

#[test]
fn a_cycle_longer_than_the_budget_is_found_as_any_cycle_is() {
    for start in [0, 3, 10] {
        let mut engine = Engine::new(World::default());
        engine.set_max_depth(4);
        let shown = engine.ask(&Ring(start));
        assert!(shown.starts_with("Ring(0) -> Ring(1) -> "), "{shown}");
        assert_eq!(shown.matches("->").count(), RING as usize, "{shown}");
        for n in 0..RING {
            assert_eq!(engine.ask(&Ring(n)), shown);
        }
    }
}

/// A ring far longer than the budget: `Long(n)` asks for the next, and
/// the last for the first.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Long(u32);

const LONG: u32 = 20_000;

impl Question<World> for Long {
    type Answer = (usize, String);

    fn compute(&self, cx: &Cx<'_, World>) -> Result<(usize, String), CutShort> {
        cx.ask(&Long((self.0 + 1) % LONG))
    }

    /// How many questions are in the cycle, and the first.
    fn recover(&self, cycle: &Cycle) -> (usize, String) {
        let first = cycle.participants()[0].to_string();
        (cycle.participants().len(), first)
    }
}

/// A cycle much longer than the budget is found on a thread whose stack
/// holds only a few computations: the stack it takes is bounded by the
/// budget, not by the cycle's length. Each question in it gets its
/// recovery, the same from wherever it is entered.
#[test]
fn a_cycle_longer_than_the_budget_takes_no_more_stack_than_the_budget() {
    thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| {
            for start in [0, 7_777, LONG - 1] {
                let mut engine = Engine::new(World::default());
                engine.set_max_depth(4);
                let found = engine.ask(&Long(start));
                assert_eq!(found, (LONG as usize, "Long(0)".to_owned()));
                for n in (0..LONG).step_by(997) {
                    assert_eq!(engine.ask(&Long(n)), found);
                }
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

/// Many threads entering a cycle longer than the budget at once each find
/// it, and every question in it gets the same recovery.
#[test]
fn a_cycle_longer_than_the_budget_is_found_on_many_threads_at_once() {
    for _ in 0..10 {
        let mut engine = Engine::new(World::default());
        engine.set_max_depth(4);
        let questions: Vec<Long> = (0..32).map(|n| Long(n * 613 % LONG)).collect();
        let answers = engine.ask_all(&Threads(8), &questions);
        for answer in answers {
            assert_eq!(answer, (LONG as usize, "Long(0)".to_owned()));
        }
    }
}

/// A short ring whose questions each say what the next gave them, so that
/// one computed with the next's recovery gives other than its own.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Told(u32);

const TOLD: u32 = 3;

impl Question<World> for Told {
    type Answer = String;

    fn compute(&self, cx: &Cx<'_, World>) -> Result<String, CutShort> {
        let next = cx.ask(&Told((self.0 + 1) % TOLD))?;
        Ok(format!("{} was told {next}", self.0))
    }

    fn recover(&self, cycle: &Cycle) -> String {
        cycle.to_string()
    }
}

/// A question of a cycle longer than the budget that another runner is
/// computing when a request finds the cycle gets its recovery too, as one
/// asked for after does: which questions get theirs does not depend on
/// timing. Each runner here can hold one question, so every cycle is
/// found by a request.
#[test]
fn a_cycle_longer_than_the_budget_entered_on_many_threads_gives_each_its_recovery() {
    let questions: Vec<Told> = (0..TOLD).cycle().take(8).map(Told).collect();
    for round in 0..2_000 {
        let mut engine = Engine::new(World::default());
        engine.set_max_depth(1);
        let answers = if round == 0 {
            engine.ask_all(&Sequential, &questions)
        } else {
            engine.ask_all(&Threads(4), &questions)
        };
        for answer in answers {
            assert_eq!(answer, "Told(0) -> Told(1) -> Told(2) -> Told(0)");
        }
    }
}

/// A ring that ends at the question the input `"end"` names, if it names
/// one of its questions, and is a cycle otherwise.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Breakable(u32);

impl Question<World> for Breakable {
    type Answer = String;

    fn compute(&self, cx: &Cx<'_, World>) -> Result<String, CutShort> {
        cx.env().count(self);
        if *cx.ask(&Text("end"))? == *self.0.to_string() {
            return Ok(format!("ends at {}", self.0));
        }
        cx.ask(&Breakable((self.0 + 1) % RING))
    }

    fn recover(&self, cycle: &Cycle) -> String {
        format!("a cycle of {}", cycle.participants().len())
    }
}

/// A recovery given to a question in a cycle longer than the budget
/// records nothing it depends on, so it is computed again, not trusted,
/// once anything changes.
#[test]
fn a_cycle_longer_than_the_budget_is_found_again_after_a_change() {
    let mut engine = Engine::new(world(&[("end", "none")]));
    engine.set_max_depth(3);
    assert_eq!(engine.ask(&Breakable(2)), "a cycle of 11");
    engine.set(&Text("end"), "5".into());
    assert_eq!(engine.ask(&Breakable(2)), "ends at 5");
    assert_eq!(engine.ask(&Breakable(8)), "ends at 5");
    engine.set(&Text("end"), "none".into());
    assert_eq!(engine.ask(&Breakable(4)), "a cycle of 11");
}

/// A chain of questions that each weigh `W`, and that record how many of
/// them are being computed on the thread at once.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Heavy<const W: usize>(u32);

thread_local! {
    /// How many [`Heavy`] computations are under way on this thread, and
    /// the most there have been.
    static HEAVY: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

impl<const W: usize> Question<World> for Heavy<W> {
    type Answer = u32;

    const WEIGHT: usize = W;

    fn compute(&self, cx: &Cx<'_, World>) -> Result<u32, CutShort> {
        HEAVY.with(|heavy| {
            let (now, most) = heavy.get();
            heavy.set((now + 1, most.max(now + 1)));
        });
        let below = match self.0 {
            0 => Ok(0),
            n => cx.ask(&Heavy::<W>(n - 1)).map(|below| below + 1),
        };
        HEAVY.with(|heavy| {
            let (now, most) = heavy.get();
            heavy.set((now - 1, most));
        });
        below
    }

    fn recover(&self, _: &Cycle) -> u32 {
        unreachable!("a chain ends")
    }
}

/// The budget is a total weight: questions that weigh more nest less
/// deeply, and one that weighs more than the whole budget is still
/// computed, one at a time.
#[test]
fn heavier_questions_nest_less_deeply() {
    let most = |ask: &dyn Fn(&Engine<World>) -> u32, budget: usize| {
        HEAVY.with(|heavy| heavy.set((0, 0)));
        let mut engine = Engine::new(World::default());
        engine.set_max_depth(budget);
        assert_eq!(ask(&engine), 30);
        HEAVY.with(|heavy| heavy.get().1)
    };
    assert_eq!(most(&|engine| engine.ask(&Heavy::<1>(30)), 12), 12);
    assert_eq!(most(&|engine| engine.ask(&Heavy::<4>(30)), 12), 3);
    assert_eq!(most(&|engine| engine.ask(&Heavy::<5>(30)), 12), 2);
    assert_eq!(most(&|engine| engine.ask(&Heavy::<20>(30)), 12), 1);
}
