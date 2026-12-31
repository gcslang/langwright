//! Run the same requests against the pinned front end and the candidate.
//! Only deterministic observations go to stdout.
use gcsl2::{
    Answer, Bindings, Load, MemoryHost, OperationCall, Options, Program, Sequential, Session,
    SourceMap, Stop, Want, run,
};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

fn main() {
    // Include every UTF-8 truncation, particularly contextual keywords,
    // missing names, mode transitions and trailing incomplete operators.
    for sample in [
        "# α\r\nimport alpha, beta as b from tools\nfn next(x: Int) { x }",
        "fn (x: Int) { x }\nfn after() { 1 }",
        "import name:: as alias from tools\nfn after() { 1 }",
        "import build@zlib, Toolchain::C@gcc as cc from tools\r\n",
        "import Toolchain::*, from as f from libs/host",
        "import name:: as next from x\nimport a as\nfoo from y",
        "import `α` as `b` from \"pkg/{name}\" # end",
        "x = a?..b + 2 **= 3 //= 4 != 5 ... 6 ?? foo?.bar",
        "x = \"a{f(\"β{b}\")}\"\nnext = r\"{literal}\"",
    ] {
        for end in (0..=sample.len()).filter(|&i| sample.is_char_boundary(i)) {
            let text = &sample[..end];
            let parsed = gcsl2_syntax::parse(gcsl2::FileId::from_index(7), text);
            assert_eq!(parsed.syntax().to_string(), text);
            println!(
                "syntax {text:?} {:?} {:?} {} {} {:?}",
                gcsl2_syntax::lexer::lex(text),
                parsed.diagnostics(),
                parsed.has_properties(),
                parsed.nested_too_deeply(),
                parsed.imports().collect::<Vec<_>>()
            );
            for item in parsed.imports().flat_map(|import| import.items()) {
                println!(
                    "item {:?} {:?}",
                    item.name().map(|n| n.syntax().text_range()),
                    item.alias().map(|a| a.text())
                );
            }
            for stmt in parsed.root().statements() {
                if let gcsl2_syntax::ast::Stmt::FnDef(f) = stmt {
                    println!(
                        "function {:?} {:?}",
                        f.syntax().text_range(),
                        f.name().map(|n| n.text())
                    );
                }
            }
            println!("{:#?}", parsed.syntax());
        }
    }

    for module in [false, true] {
        let file = Path::new(if module {
            "/m/mod.gcsl"
        } else {
            "/standalone.gcsl"
        });
        let mut host =
            MemoryHost::new().with_file(file, "fn inc(x: Int) { x + 1 }\nvalue = inc(2)\n");
        if module {
            host = host.with_file("/m/consumer.gcsl", "result = inc(value)\n");
        }
        let mut session = Session::new(Arc::new(host), &Options::new());
        for edit in [
            None,
            None,
            Some("fn inc(x: Int) { x + 2 }\nvalue = inc(2)\n"),
            Some("fn inc(x: Int) { x + }\nvalue = inc(2)\n"),
            Some("fn inc(x: Int) { x + missing }\nvalue = inc(2)\n"),
            Some("fn inc(x: Int) { x + 1 }\nvalue = inc(2)\n"),
        ] {
            if let Some(text) = edit {
                session.set_text(file, text);
            }
            println!("request {file:?} {edit:?}");
            let before = trial_counter::totals();
            let start = Instant::now();
            let analysis = if module {
                session.analyze_module(&Sequential, Path::new("/m"))
            } else {
                session.analyze_file(&Sequential, file)
            }
            .unwrap();
            let elapsed = start.elapsed();
            let after = trial_counter::totals();
            eprintln!(
                "allocations={} requested_bytes={}",
                after.0 - before.0,
                after.1 - before.1
            );
            let counts = session.computations();
            let sources = session.sources();
            let bytes: usize = (0..sources.len())
                .map(|i| {
                    sources
                        .file(gcsl2::FileId::from_index(i as u32))
                        .text()
                        .len()
                })
                .sum();
            eprintln!(
                "{file:?} {elapsed:?} source_bytes={bytes} {counts:?} {:?}",
                session.phases()
            );
            println!("dependency {counts:?}");
            for d in &analysis.diagnostics {
                println!("label {d:?}");
            }
            print!(
                "{}",
                gcsl2::diagnostics::render(
                    &analysis.diagnostics,
                    &sources,
                    gcsl2::diagnostics::Color::Never
                )
            );
            for path in [file, Path::new("/m/consumer.gcsl")] {
                if let Some(id) = session.file(path) {
                    for occ in analysis.occurrences(id) {
                        let sym = analysis.symbol(occ.symbol);
                        println!("role {path:?} {occ:?} {} {:?}", sym.name, sym.role);
                    }
                    println!(
                        "calls {:?} hints {:?}",
                        analysis.calls(id),
                        analysis.inlay_hints(id)
                    );
                }
            }
        }
    }
    let mut bindings = Bindings::new();
    bindings.operation("test:write", |call: &OperationCall<'_>| {
        println!("effect {} {:?}", call.order().unwrap().number, call.place());
        Answer::Value(run(&mut SourceMap::new(), "unit", "{}").value.unwrap())
    });
    let load = Load {
        files: Arc::new(MemoryHost::new()),
        options: Options::new(),
        module_name: Some("test"),
        jobs: &Sequential,
        bindings,
    };
    let loaded = Program::load_text(
        load,
        "input.gcsls",
        "extern fn write() -> {}\nwrite()\nwrite()\n1",
    );
    let program = loaded.program.unwrap();
    let mut request = program.request(Want::Look(program.root()));
    assert!(matches!(request.run(), Stop::Finished(Ok(_))));
}
