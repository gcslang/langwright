//! Inspect a Folio tree and source-relative diagnostics from standard input.
use langwright_folio::Revision;
use langwright_source::Source;
use std::io::{self, Read};
fn main() -> io::Result<std::process::ExitCode> {
    let mut text = String::new();
    io::stdin().read_to_string(&mut text)?;
    let rev = Revision::open(Source::new(text))
        .ok_or_else(|| io::Error::other("file exceeds Rowan limit"))?;
    if std::env::args().nth(1).as_deref() == Some("tree") {
        println!("{:#?}", rev.syntax.root);
    }
    for d in &rev.diagnostics {
        eprintln!("{:?} {}", d.primary.span.bytes(), d.message);
    }
    Ok(std::process::ExitCode::from(u8::from(
        !rev.diagnostics.is_empty(),
    )))
}
