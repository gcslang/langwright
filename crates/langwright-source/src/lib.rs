//! Immutable UTF-8 inputs and diagnostics parameterised by location.
//!
//! Source identities are independent of paths, editor document versions
//! and query revisions. A host maps its handles to sources, retains the
//! snapshots needed by outstanding answers, and owns publication.

mod diagnostic;
mod index;

pub use diagnostic::{Applicability, Diagnostic, Edit, Label, Severity, Suggestion};
pub use index::LineIndex;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

fn fresh() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .expect("exhausted source identities")
}

/// A process-local identity for the lifetime of one logical input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceId(u64);

/// A specific text revision. Two edits of the same base get distinct keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceKey {
    id: SourceId,
    revision: u64,
}

impl SourceKey {
    /// The input this revision belongs to.
    pub fn id(self) -> SourceId {
        self.id
    }
}

/// The unit used for editor columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    /// UTF-8 bytes.
    Utf8,
    /// UTF-16 code units.
    Utf16,
}

/// Zero-based line and column. A column excludes the line terminator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    /// Row in the input.
    pub line: u64,
    /// Offset from the start of the row in the chosen encoding.
    pub column: u64,
}

/// A validated half-open byte range in one exact revision.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Span {
    key: SourceKey,
    bytes: Range<u64>,
}

impl Span {
    /// Required revision.
    pub fn key(&self) -> SourceKey {
        self.key
    }
    /// Relative byte offsets.
    pub fn bytes(&self) -> Range<u64> {
        self.bytes.clone()
    }
}

/// Why a location or edit was rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    /// Reversed, out of bounds, or inside a multibyte scalar.
    Range,
    /// A required input is missing, ambiguous or at another revision.
    Source,
    /// Simultaneous changes overlap or share the same start.
    Overlap,
}

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Range => "invalid UTF-8 byte range",
            Self::Source => "missing, ambiguous or stale source",
            Self::Overlap => "conflicting edits",
        })
    }
}
impl std::error::Error for Invalid {}

/// Immutable input. Clones share text and lazy line-start storage.
#[derive(Clone)]
pub struct Source {
    key: SourceKey,
    text: Arc<str>,
    lines: Arc<OnceLock<LineIndex>>,
}

impl Source {
    /// Start a new source generation, even if the text was seen before.
    pub fn new(text: impl Into<Arc<str>>) -> Self {
        Self::make(SourceId(fresh()), text.into(), None)
    }

    fn make(id: SourceId, text: Arc<str>, index: Option<LineIndex>) -> Self {
        let lines = OnceLock::new();
        if let Some(index) = index {
            let _ = lines.set(index);
        }
        Self {
            key: SourceKey {
                id,
                revision: fresh(),
            },
            text,
            lines: Arc::new(lines),
        }
    }

    /// Exact identity and revision.
    pub fn key(&self) -> SourceKey {
        self.key
    }
    /// Unmodified text, including original line endings.
    pub fn text(&self) -> &str {
        &self.text
    }

    fn index(&self) -> &LineIndex {
        self.lines.get_or_init(|| LineIndex::new(&self.text))
    }

    /// Check bounds and Unicode boundaries before constructing a location.
    pub fn span(&self, bytes: Range<u64>) -> Result<Span, Invalid> {
        let start = usize::try_from(bytes.start).map_err(|_| Invalid::Range)?;
        let end = usize::try_from(bytes.end).map_err(|_| Invalid::Range)?;
        self.text.get(start..end).ok_or(Invalid::Range)?;
        Ok(Span {
            key: self.key,
            bytes,
        })
    }

    /// Read a location only if it was produced for this exact snapshot.
    pub fn slice(&self, span: &Span) -> Result<&str, Invalid> {
        if span.key != self.key {
            return Err(Invalid::Source);
        }
        Ok(&self.text[span.bytes.start as usize..span.bytes.end as usize])
    }

    /// Apply simultaneous edits against this base. Validate the full group
    /// before making a new revision. Empty groups retain their original key.
    pub fn edited(&self, edits: &[Edit<Span>]) -> Result<Self, Invalid> {
        if edits.is_empty() {
            return Ok(self.clone());
        }
        for edit in edits {
            self.slice(&edit.span)?;
        }
        let mut ordered: Vec<_> = edits.iter().collect();
        ordered.sort_unstable_by_key(|e| e.span.bytes.start);
        for pair in ordered.windows(2) {
            let (a, b) = (&pair[0].span.bytes, &pair[1].span.bytes);
            if a.end > b.start || a.start == b.start {
                return Err(Invalid::Overlap);
            }
        }
        let mut text = Cow::Borrowed(self.text());
        let mut index = self.lines.get().cloned();
        for edit in ordered.into_iter().rev() {
            let bytes = &edit.span.bytes;
            let range = bytes.start as usize..bytes.end as usize;
            if let Some(lines) = &mut index {
                lines.replace(&mut text, range, &edit.replacement);
            } else {
                text.to_mut().replace_range(range, &edit.replacement);
            }
        }
        Ok(Self::make(self.key.id, Arc::from(text.as_ref()), index))
    }

    /// Capture a file-relative diagnostic for reuse with identical bytes.
    /// Check every field now, including edits in alternative suggestions.
    pub fn relative(&self, report: Diagnostic<Range<u64>>) -> Result<RelativeDiagnostic, Invalid> {
        let report = report.try_map(|bytes| self.span(bytes).map(|span| span.bytes))?;
        Ok(RelativeDiagnostic {
            text: self.text.clone(),
            report,
        })
    }
}

/// A reusable diagnostic for a single exact input text. Language options
/// and grammar version remain part of the caller's parse cache key.
#[derive(Clone, Debug)]
pub struct RelativeDiagnostic {
    text: Arc<str>,
    report: Diagnostic<Range<u64>>,
}

impl RelativeDiagnostic {
    /// Materialise every label and fix in the target's own coordinates.
    pub fn attach(&self, target: &Source) -> Result<Diagnostic<Span>, Invalid> {
        if !Arc::ptr_eq(&self.text, &target.text) && self.text != target.text {
            return Err(Invalid::Source);
        }
        self.report.clone().try_map(|bytes| target.span(bytes))
    }
}

/// A group of simultaneous edits and all source revisions used to decide
/// the change. The host must still recheck the keys during installation.
#[derive(Default)]
pub struct EditPlan {
    reads: BTreeMap<SourceId, SourceKey>,
    writes: BTreeMap<SourceId, Vec<Edit<Span>>>,
}

impl EditPlan {
    /// Guard a source even if no edit targets it.
    pub fn require(&mut self, key: SourceKey) -> Result<(), Invalid> {
        if *self.reads.entry(key.id).or_insert(key) != key {
            return Err(Invalid::Source);
        }
        Ok(())
    }

    /// Add a replacement, automatically guarding the target.
    pub fn push(&mut self, edit: Edit<Span>) -> Result<(), Invalid> {
        self.require(edit.span.key)?;
        self.writes.entry(edit.span.key.id).or_default().push(edit);
        Ok(())
    }

    /// All source keys to revalidate when installing the proposed outputs.
    pub fn inputs(&self) -> impl Iterator<Item = SourceKey> + '_ {
        self.reads.values().copied()
    }

    /// Prepare all changed snapshots or return one error without mutation.
    /// Pass exactly one current snapshot per required identity.
    pub fn prepare<'a>(
        &self,
        current: impl IntoIterator<Item = &'a Source>,
    ) -> Result<Vec<Source>, Invalid> {
        let mut bases = BTreeMap::new();
        for source in current {
            if bases.insert(source.key.id, source).is_some() {
                return Err(Invalid::Source);
            }
        }
        for key in self.inputs() {
            if bases.get(&key.id).map(|s| s.key) != Some(key) {
                return Err(Invalid::Source);
            }
        }
        self.writes
            .iter()
            .map(|(id, edits)| bases[id].edited(edits))
            .collect()
    }
}
