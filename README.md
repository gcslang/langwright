# Langwright

Langwright is a Rust toolkit for building languages. Its dependency-free query and source crates can be used independently of Rowan syntax and LSP support. Each language chooses its own syntax, semantics, output and execution model.

## Start here

[Build a language from a grammar](AUTHORING.md). The [Folio example](consumers/folio/folio.lw) generates its scanner, predictive parser and typed views at build time. Its [editor tests](consumers/folio/tests/workflow.rs) cover incomplete input, navigation and guarded fixes.

The [headless consumer](consumers/headless/tests/revisions.rs) moves a name two bytes down a document. Its spelling stays the same. The cached validity check survives the edit, the diagnostic moves, and applying the old fix fails. Applying the new one removes the diagnostic. The example uses only public interfaces.

- [langwright-query](crates/langwright-query/src/lib.rs) tracks dependencies between typed questions, including missing inputs. The host controls concurrency and input publication. [Request leases](crates/langwright-query/src/request.rs) support cancellation, staged updates and process-local snapshot stamps.
- [langwright-source](crates/langwright-source/src/lib.rs) keeps immutable UTF-8 revisions and a lazy line index. It checks UTF-8 and UTF-16 positions, validates spans and prepares simultaneous edits. [Diagnostics](crates/langwright-source/src/diagnostic.rs) accept a language's own location type. Reusable single-file reports can attach to equal source bytes while keeping labels and suggestions bound to the right revision.

See [package queries](consumers/headless/tests/package.rs) and [source checks](consumers/headless/tests/source.rs) for the individual contracts.

### Integration rules

1. The host supplies immutable backing inputs for a read or revalidates them at publication. Hold a read lease across related queries. Changes require an exclusive engine borrow. Keep the snapshot stamp with an answer and recheck it before use. Input changes can supersede a completed answer.
2. Use a fresh cancellation token per independent request. Long computations call `cx.checkpoint()?` between chunks. A cancelled waiter can leave a shared computation, and the producer can finish for remaining readers. Cancellable waits currently check the token at five-millisecond intervals. Cancellation cannot interrupt an arbitrary host call.
3. A source key identifies exactly one immutable revision in this process. Hosts map their own document identities to these handles. A relative report can be reused only when the parse inputs also agree. A query returning absolute locations must track the source revision.
4. All edits in one plan use the same base for each source. Guard read-only dependencies too. The host rechecks every required key when installing all outputs together. Publication, undo and saving belong to the document owner. Sequential protocol changes use intermediate text and must be converted separately.

## Build a language fragment

Start with [the independent fragment](consumers/headless/tests/fragment.rs) and run `cargo test -p langwright-headless --test fragment` from this directory. Only the comparison driver needs GCSL2.

1. Declare ordered `kinds!` and one `literals!` scanner per mode. Each scanner returns the longest matching prefix or None. The host consumes words, handles mode transitions and guarantees progress on unknown input. `words!` classifies complete words.
2. Give the parser a [Builder](crates/langwright-syntax/src/lib.rs). Its tokens consume consecutive bytes. Validate the u32 size bound first. Use [productions!](crates/langwright-syntax/src/generate.rs) inside the parser impl. Each declarative node and typed rule uses the same `Production` implementation. When migrating from the original macro, implement `begin` and `end` as in the [fragment parser](consumers/headless/tests/fragment.rs). An expect consumes a match or invokes a recovery method. A choose calls a predicate and selects one branch. A declarative `call` requires a unit-returning production or handwritten hook. Use a typed rule for `Result` and propagate failures with `?` or handle them explicitly. Use take only after proving the lookahead. The language controls synchronization and recursion limits.
3. Define checked casts and generate optional direct-child views with `children!`. Give distinct roles separate node kinds whenever recovery can omit an earlier occurrence. Compare the generated and handwritten trees at each incomplete prefix.
4. Share a Resident for a fixed text and dialect. Use tracked host inputs to resolve names. The example invalidates navigation independently of syntax and rejects backend locations from a different listing revision.
5. For an LSP use [editor](crates/langwright-editor/src/lib.rs) for position conversion and sequential batches. Its compatibility policy clamps columns beyond line end. The strict source API rejects them. [SerialQueue](crates/langwright-editor/src/queue.rs) schedules one active job. The server rechecks document revisions before sending results.

## Checks

Use Rust 1.96 or later. From this directory run

```sh
cargo fmt --all -- --check
cargo test --workspace --locked --offline
cargo clippy --workspace --locked --offline --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --locked --offline --no-deps
```

See the [trial record](TRIALS.md) for coverage and outstanding work.

### GCSL2 parity

```sh
python3 tools/gcsl/compare.py
```

The [comparison driver](tools/gcsl/compare.py) needs a sibling GCSL2 repository at `../gcsl` with commit `cca8587edf3222c64ec5c3fdda52377f464b2738`, a populated offline Cargo cache (run `cargo fetch --locked` from GCSL2 first), Git and tar. Each run creates two fresh archives below `target/` and retains the builds and logs for inspection. Allow several GiB. It uses two Cargo jobs. The oracle is pristine. The candidate overlays the local migrated packages, session and file adapter, and lockfile. Keep unrelated edits out of these paths.

The oracle uses the original engine and diagnostics. The candidate uses the Langwright revision selected by the local GCSL2 manifests, including generated syntax and the editor adapters. Both run the same selected library and integration suites and [script and module replay](tools/gcsl/trace.rs). The client records both sides of a versioned quick-fix exchange with the real CLI server. Only the temporary document URI is normalised. The comparison also checks that altered diagnostic labels, symbol roles, computation counts and effect order are detected.

Inspect each archive's `test.log`, `trace.log`, `protocol.log` and `metrics.log`. The isolated [allocator probe](tools/gcsl/counter/src/lib.rs) counts gross allocation requests including reallocations during each analysis. These debug timings and byte counts do not establish production latency or peak memory.

## Origin and licence

The engine, its tests and contention example, the diagnostic data model and the incremental line-start algorithm were adapted from GCSL2 at the pin above. Retain the original notices. Distributed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).

## Sharing grammar rules across parsers

[Input](crates/langwright-syntax/src/input.rs) navigates both borrowed raw tokens and owned semantic inputs. Save positions in the same stream you will rewind. Raw positions include trivia. A journal uses significant input positions, which exclude trivia. Neither position is a byte offset.

Implement `Production<K>` on your parser. A direct builder starts a node in `begin` and finishes it in `end`. A rewindable parser returns an open journal marker from `begin` and closes it in `end`. For example, inside a parser implementation with a language-defined `read_name` method:

```rust,ignore
langwright_syntax::productions! {
    fn name(role: &str) -> Result<Name<'s>, Error> = Kind::Name => |p| {
        let token = p.read_name(role)?;
        Ok(Name(token))
    }
}
```

The generated method closes the scope even on a returned error. The enclosing rule decides where recovery resumes. Every `children!` accessor requires a checked `cast` on the child type. A kind filter narrows the search and the cast validates the selected node. The [shared rule test](crates/langwright-syntax/tests/shared.rs) runs one fallible rule with both builders and compares the trees and parser results.

## Adapting a parser that rewinds

[Lexed](crates/langwright-syntax/src/lexed.rs) accepts the end offset of each raw token. Its callback receives the exact source slice and byte range for a significant token, so a compiler can retain borrowed names and decoded literals. Report trivia separately. Wrap the returned values in `Input::new`. Its slice end represents EOF.

Select the mode once with `Lexed::with_projection`. The pair returned by `finish()` contains semantic inputs and the matching journal. The journal retains the source reference and any raw leaves. With `InputsOnly`, lexer and journal skip recording and reserve zero slots for raw leaves, events and open markers. Semantic inputs and language-owned results still use storage. Choose `Lossless` when you need the tree.

Use a [Journal](crates/langwright-syntax/src/journal.rs) when the parser can move backwards during recovery. Open a marker at the significant token index before a production. Close it at the exclusive end on success. When recovery resumes earlier than the failed parse reached, call recover on the enclosing marker with the actual resume index and the language's error kind. This discards tentative child events without losing their source text. Recovery invalidates all descendant markers. A recording journal rejects discarded or foreign markers before changing its stack. Call `journal.build(root_kind)` once. It returns a lossless tree or `None` for compiler-only parses. The parser still owns its diagnostics, synchronization rules, resource limits and semantic result.

The [rewind example](crates/langwright-syntax/tests/recovery.rs) shows how a skipped region and a following valid sibling share one source. For non-rewinding parsers the direct builder remains available.
