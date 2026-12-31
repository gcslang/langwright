//! How a host runs jobs on its own threads: see the [crate
//! documentation](crate#threads).

/// A way to run jobs, which a host gives so that a request needing many
/// answers at once has them computed on its threads. The language never
/// starts a thread of its own.
pub trait Jobs: Sync {
    /// Runs `job(0)`, `job(1)`, … up to `job(count - 1)`, each once, in
    /// any order, on any threads, the calling one included, and returns
    /// once all have finished.
    ///
    /// A job does only the front end's own work, which never waits for the
    /// host, so it is safe to run a job on a thread the host also uses for
    /// other work, and to wait for it there.
    fn run(&self, count: usize, job: &(dyn Fn(usize) + Sync));
}

/// Runs each job in turn on the calling thread: what a request does when
/// its host gives no way to run jobs.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sequential;

impl Jobs for Sequential {
    fn run(&self, count: usize, job: &(dyn Fn(usize) + Sync)) {
        for index in 0..count {
            job(index);
        }
    }
}
