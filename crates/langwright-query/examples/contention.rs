//! Measures how computing many small answers, and asking for known ones,
//! scales with threads: `contention THREADS`.
//!
//! Each of 200,000 questions asks one other, as a check of a definition
//! asks for what it calls, and does almost nothing else, so the time is
//! the engine's own.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use langwright_query::{CutShort, Cx, Cycle, Engine, Jobs, Question};

const COUNT: u64 = 200_000;

/// A question that asks for a leaf.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Node(u64);

/// A question that asks for nothing.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Leaf(u64);

impl Question<()> for Node {
    type Answer = u64;

    fn compute(&self, cx: &Cx<'_, ()>) -> Result<u64, CutShort> {
        Ok(cx.ask(&Leaf(self.0 / 2))? + 1)
    }

    fn recover(&self, _: &Cycle) -> u64 {
        0
    }
}

impl Question<()> for Leaf {
    type Answer = u64;

    fn compute(&self, _: &Cx<'_, ()>) -> Result<u64, CutShort> {
        Ok(self.0)
    }

    fn recover(&self, _: &Cycle) -> u64 {
        0
    }
}

fn main() {
    let threads: usize = std::env::args()
        .nth(1)
        .and_then(|arg| arg.parse().ok())
        .unwrap_or(1);
    let jobs = Threads(threads);
    let engine = Engine::new(());
    let questions: Vec<Node> = (0..COUNT).map(Node).collect();
    let start = Instant::now();
    let computed = engine.ask_all(&jobs, &questions);
    let compute = start.elapsed();
    let start = Instant::now();
    let known = engine.ask_all(&jobs, &questions);
    let ask = start.elapsed();
    assert_eq!(computed, known);
    let per = |took: std::time::Duration| took.as_secs_f64() * 1e9 / COUNT as f64;
    println!(
        "{threads} threads: computing {:.0} ns per question, asking a known one {:.0} ns",
        per(compute),
        per(ask)
    );
}

/// Jobs on this many threads, each taking the next job until none are
/// left.
struct Threads(usize);

impl Jobs for Threads {
    fn run(&self, count: usize, job: &(dyn Fn(usize) + Sync)) {
        let next = AtomicUsize::new(0);
        let work = || {
            loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= count {
                    break;
                }
                job(index);
            }
        };
        std::thread::scope(|scope| {
            for _ in 1..self.0 {
                scope.spawn(work);
            }
            work();
        });
    }
}
