//! What a cycle is reported as: see the [crate documentation](crate#cycles).

use std::any::Any;
use std::fmt;
use std::sync::Arc;

/// The questions in a cycle, each of which gets the answer its
/// [`Question::recover`](crate::Question::recover) gives for it.
#[derive(Clone, Debug)]
pub struct Cycle {
    participants: Vec<Participant>,
}

/// A question in a [`Cycle`].
#[derive(Clone)]
pub struct Participant {
    /// Its key, as its `Debug` shows it.
    shown: String,
    key: Arc<dyn Any + Send + Sync>,
}

impl Participant {
    pub(crate) fn new<Q: Clone + fmt::Debug + Send + Sync + 'static>(key: &Q) -> Self {
        Self {
            shown: format!("{key:?}"),
            key: Arc::new(key.clone()),
        }
    }

    /// Its key, if it is a question of type `Q`.
    pub fn key<Q: 'static>(&self) -> Option<&Q> {
        self.key.downcast_ref()
    }
}

impl fmt::Debug for Participant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.shown)
    }
}

impl fmt::Display for Participant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.shown)
    }
}

impl Cycle {
    /// The cycle through `participants`, in the order each asks for the
    /// next, the last asking for the first. It is turned to start with the
    /// one whose key is shown first in order, so that it is the same
    /// whichever question was asked for first.
    pub(crate) fn new(mut participants: Vec<Participant>) -> Self {
        let first = participants
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.shown.cmp(&b.shown))
            .map_or(0, |(index, _)| index);
        participants.rotate_left(first);
        Self { participants }
    }

    /// The questions in it, each asking for the next, and the last for the
    /// first.
    pub fn participants(&self) -> &[Participant] {
        &self.participants
    }

    /// The keys of the questions of type `Q` in it, in order.
    pub fn keys<Q: 'static>(&self) -> impl Iterator<Item = &Q> {
        self.participants.iter().filter_map(Participant::key)
    }

    /// Whether `key` is the first question of its type in it: the one
    /// whose recovery reports the cycle, if each kind reports it once.
    pub fn is_first<Q: PartialEq + 'static>(&self, key: &Q) -> bool {
        self.keys::<Q>().next() == Some(key)
    }
}

impl fmt::Display for Cycle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for participant in &self.participants {
            write!(f, "{participant} -> ")?;
        }
        match self.participants.first() {
            Some(first) => write!(f, "{first}"),
            None => Ok(()),
        }
    }
}
