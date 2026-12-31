/// How serious a diagnostic is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Severity {
    /// The program cannot be run, or running it failed.
    Error,
    /// The program can be run, but something about it is probably wrong.
    Warning,
}

/// A span with an optional message about it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Label<S> {
    /// What the label points at.
    pub span: S,
    /// What it says about it; empty for none.
    pub message: String,
    /// Whether it is a note of its own, shown after the problem with the
    /// source at its span, such as a step of a failure's trace, rather
    /// than a label in the problem's own snippet.
    pub related: bool,
}

/// A replacement of a span of source text.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Edit<S> {
    /// The text to replace; empty to insert.
    pub span: S,
    /// What to put in its place.
    pub replacement: String,
}

impl<S> Edit<S> {
    /// Replaces `span` with `replacement`.
    pub fn new(span: S, replacement: impl Into<String>) -> Self {
        Self {
            span,
            replacement: replacement.into(),
        }
    }
}

/// How sure a [`Suggestion`] is to be what the author meant.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Applicability {
    /// The fix is certainly right: a tool can apply it without asking.
    Certain,
    /// The fix is a likely guess, such as one of several names that could
    /// have been meant: an editor can offer it, but only the author can
    /// choose it.
    Possible,
}

/// A fix made of edits to the source: an editor can offer it as a quick
/// fix, and a tool can apply it if it is [`Applicability::Certain`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Suggestion<S> {
    /// What the fix does.
    pub message: String,
    /// The edits that make it, which do not overlap.
    pub edits: Vec<Edit<S>>,
    /// How sure the fix is.
    pub applicability: Applicability,
}

/// A problem with a program.
///
/// A diagnostic always points at the place most responsible for the problem,
/// its primary label. Secondary labels point at related places, notes add
/// context, help suggests what to do, and suggestions are fixes that can be
/// applied mechanically.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Diagnostic<S> {
    /// How serious it is.
    pub severity: Severity,
    /// A one-line statement of the problem.
    pub message: String,
    /// Where the problem is.
    pub primary: Label<S>,
    /// Related places: labels in the problem's snippet, and notes that
    /// point at places of their own, in order.
    pub secondary: Vec<Label<S>>,
    /// Context that has no place of its own in the source.
    pub notes: Vec<String>,
    /// Advice on fixing the problem.
    pub help: Vec<String>,
    /// Fixes that can be applied mechanically.
    pub suggestions: Vec<Suggestion<S>>,
}

impl<S> Diagnostic<S> {
    /// An error about `span`.
    pub fn error(message: impl Into<String>, span: S) -> Self {
        Self::new(Severity::Error, message.into(), span)
    }

    /// A warning about `span`.
    pub fn warning(message: impl Into<String>, span: S) -> Self {
        Self::new(Severity::Warning, message.into(), span)
    }

    fn new(severity: Severity, message: String, span: S) -> Self {
        Self {
            severity,
            message,
            primary: Label {
                span,
                message: String::new(),
                related: false,
            },
            secondary: Vec::new(),
            notes: Vec::new(),
            help: Vec::new(),
            suggestions: Vec::new(),
        }
    }

    /// Sets the message on the primary label.
    #[must_use]
    pub fn with_primary_label(mut self, message: impl Into<String>) -> Self {
        self.primary.message = message.into();
        self
    }

    /// Adds a secondary label.
    #[must_use]
    pub fn with_label(mut self, span: S, message: impl Into<String>) -> Self {
        self.secondary.push(Label {
            span,
            message: message.into(),
            related: false,
        });
        self
    }

    /// Adds a note.
    #[must_use]
    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    /// Adds a note that points at `span`, shown with the source there.
    #[must_use]
    pub fn with_related(mut self, span: S, message: impl Into<String>) -> Self {
        self.secondary.push(Label {
            span,
            message: message.into(),
            related: true,
        });
        self
    }

    /// Adds help.
    #[must_use]
    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help.push(help.into());
        self
    }

    /// Adds a certain fix made of one edit.
    #[must_use]
    pub fn with_suggestion(
        self,
        message: impl Into<String>,
        span: S,
        replacement: impl Into<String>,
    ) -> Self {
        self.with_edits(
            message,
            vec![Edit::new(span, replacement)],
            Applicability::Certain,
        )
    }

    /// Adds a possible fix made of one edit.
    #[must_use]
    pub fn with_possible_suggestion(
        self,
        message: impl Into<String>,
        span: S,
        replacement: impl Into<String>,
    ) -> Self {
        self.with_edits(
            message,
            vec![Edit::new(span, replacement)],
            Applicability::Possible,
        )
    }

    /// Adds a fix made of several edits, which must not overlap.
    #[must_use]
    pub fn with_edits(
        mut self,
        message: impl Into<String>,
        edits: Vec<Edit<S>>,
        applicability: Applicability,
    ) -> Self {
        self.suggestions.push(Suggestion {
            message: message.into(),
            edits,
            applicability,
        });
        self
    }

    /// Whether this is an error.
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

impl<S> Diagnostic<S> {
    /// Map every label and every proposed edit in order. A single failed
    /// mapping rejects the whole diagnostic, including all fixes.
    pub fn try_map<T, E>(self, mut map: impl FnMut(S) -> Result<T, E>) -> Result<Diagnostic<T>, E> {
        let mut label = |l: Label<S>| -> Result<_, E> {
            Ok(Label {
                span: map(l.span)?,
                message: l.message,
                related: l.related,
            })
        };
        let primary = label(self.primary)?;
        let secondary = self
            .secondary
            .into_iter()
            .map(label)
            .collect::<Result<_, E>>()?;
        let mut suggestions = Vec::with_capacity(self.suggestions.len());
        for fix in self.suggestions {
            let mut edits = Vec::with_capacity(fix.edits.len());
            for edit in fix.edits {
                edits.push(Edit::new(map(edit.span)?, edit.replacement));
            }
            suggestions.push(Suggestion {
                edits,
                message: fix.message,
                applicability: fix.applicability,
            });
        }
        Ok(Diagnostic {
            primary,
            secondary,
            suggestions,
            message: self.message,
            severity: self.severity,
            notes: self.notes,
            help: self.help,
        })
    }
}
