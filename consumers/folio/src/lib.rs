//! Folio, a small typed document language for exercising Langwright.
#[allow(missing_docs, non_snake_case, non_camel_case_types)]
pub mod syntax {
    include!(concat!(env!("OUT_DIR"), "/folio.rs"));
}

use langwright_editor::{Encoding, Lines, changed};
use langwright_source::{Diagnostic, Edit, Source, Span};
use lsp_types::{Position, Range, TextDocumentContentChangeEvent};
use std::collections::BTreeMap;
use syntax::{Atom, Declaration, Element, Token};

/// One immutable editor revision. Names are file scoped, including forward references.
pub struct Revision {
    /// Original input used by all spans.
    pub source: Source,
    /// Lossless parse, including incomplete fields.
    pub syntax: syntax::Syntax,
    /// Syntax and language reports for this revision.
    pub diagnostics: Vec<Diagnostic<Span>>,
    links: Vec<(Span, Span)>,
}

fn span(source: &Source, token: &Token) -> Span {
    let r = token.text_range();
    source
        .span(u64::from(u32::from(r.start()))..u64::from(u32::from(r.end())))
        .unwrap()
}

impl Revision {
    /// Parse, check matching tag names, and resolve expression references.
    /// The two declared types are scalar Int and opaque Text. Operators take Int.
    pub fn open(source: Source) -> Option<Self> {
        let syntax = syntax::parse(source.text())?;
        let mut diagnostics = Vec::new();
        for issue in &syntax.issues {
            let r = issue.bytes.clone();
            let msg = if issue.expected.is_empty() {
                issue.message.to_owned()
            } else {
                format!("{}: {:?}", issue.message, issue.expected)
            };
            diagnostics.push(Diagnostic::error(
                msg,
                source.span(r.start.into()..r.end.into()).unwrap(),
            ));
        }
        let mut names = BTreeMap::new();
        let document = syntax::Document::cast(syntax.root.clone()).unwrap();
        for decl in document.items().filter_map(|i| i.as_Declaration()) {
            let (Some(name), Some(ty)) = (decl.name(), decl.annotation()) else {
                continue;
            };
            if !matches!(ty.text(), "Int" | "Text") {
                diagnostics.push(Diagnostic::error(
                    "expected Int or Text",
                    span(&source, &ty),
                ));
            }
            if ty.text() == "Text"
                && decl.initializer().is_some_and(|i| {
                    i.syntax()
                        .descendants()
                        .any(|n| n.kind() == syntax::Kind::Binary)
                })
            {
                diagnostics.push(Diagnostic::error(
                    "expected Text, found Int",
                    span(&source, &ty),
                ));
            }
            let place = span(&source, &name);
            if let Some((first, _)) = names.get(name.text()) {
                diagnostics.push(
                    Diagnostic::error("duplicate declaration", place)
                        .with_label(Span::clone(first), "first declared here"),
                );
            } else {
                names.insert(name.text().to_owned(), (place, ty.text().to_owned()));
            }
        }
        let mut links = vec![];
        for node in syntax.root.descendants() {
            if let Some(el) = Element::cast(node.clone())
                && let (Some(open), Some(close)) = (el.name(), el.closing())
                && open.text() != close.text()
            {
                let target = span(&source, &close);
                diagnostics.push(
                    Diagnostic::error(
                        format!("expected closing tag {}", open.text()),
                        target.clone(),
                    )
                    .with_label(span(&source, &open), "opened here")
                    .with_possible_suggestion(
                        "match opening tag",
                        target,
                        open.text(),
                    ),
                );
            }
            let Some(atom) = Atom::cast(node) else {
                continue;
            };
            let (token, actual) = if let Some(word) = atom.as_Word() {
                let Some((definition, ty)) = names.get(word.text()) else {
                    diagnostics.push(Diagnostic::error(
                        format!("unknown name {}", word.text()),
                        span(&source, &word),
                    ));
                    continue;
                };
                links.push((span(&source, &word), definition.clone()));
                (word, ty.as_str())
            } else if let Some(number) = atom.as_Number() {
                (number, "Int")
            } else {
                continue;
            };
            let binary = atom
                .syntax()
                .ancestors()
                .any(|n| n.kind() == syntax::Kind::Binary);
            let annotation = atom
                .syntax()
                .ancestors()
                .find_map(Declaration::cast)
                .and_then(|d| d.annotation());
            if binary && actual == "Text" {
                diagnostics.push(Diagnostic::error(
                    "operators require Int",
                    span(&source, &token),
                ));
            } else if !binary
                && let Some(ty) = annotation
                && matches!(ty.text(), "Text" | "Int")
                && ty.text() != actual
            {
                diagnostics.push(Diagnostic::error(
                    format!("expected {}, found {actual}", ty.text()),
                    span(&source, &token),
                ));
            }
        }
        Some(Self {
            source,
            syntax,
            diagnostics,
            links,
        })
    }

    /// Stage sequential UTF-16 changes against one base. Reject stale batches.
    pub fn change(
        &self,
        base: langwright_source::SourceKey,
        changes: Vec<TextDocumentContentChangeEvent>,
    ) -> Option<Self> {
        if base != self.source.key() {
            return None;
        }
        let (text, _) = changed(self.source.text(), None, changes, Encoding::Utf16)?;
        let all = self.source.span(0..self.source.text().len() as u64).ok()?;
        Self::open(self.source.edited(&[Edit::new(all, text)]).ok()?)
    }
    /// Resolve a UTF-16 cursor position to the declaration's name.
    pub fn definition(&self, position: Position) -> Option<Range> {
        let lines = Lines::new(self.source.text());
        let at = lines.offset(position, Encoding::Utf16)? as u64;
        let (_, target) = self
            .links
            .iter()
            .find(|(origin, _)| origin.bytes().contains(&at))?;
        let r = target.bytes();
        Some(Range::new(
            lines.position(r.start as usize, Encoding::Utf16),
            lines.position(r.end as usize, Encoding::Utf16),
        ))
    }
}
