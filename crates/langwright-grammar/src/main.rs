//! Validate a grammar and optionally print the generated Rust.
fn main() -> std::process::ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(file) = args.next() else {
        eprintln!("usage: langwright-grammar FILE [--emit]");
        return std::process::ExitCode::FAILURE;
    };
    match std::fs::read_to_string(&file)
        .map_err(|e| e.to_string())
        .and_then(|text| langwright_grammar::compile(&text))
    {
        Ok(code) => {
            if args.next().as_deref() == Some("--emit") {
                print!("{code}");
            }
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{file}:{e}");
            std::process::ExitCode::FAILURE
        }
    }
}
