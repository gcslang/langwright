# Author a language with Langwright

Start with [Folio's grammar](consumers/folio/folio.lw). Folio is a small document language with declarations, nested tags and embedded arithmetic. Its lexer, parser and syntax views are generated. [The handwritten code](consumers/folio/src/lib.rs) checks types and names, matches tags and handles editor requests. It has no dependency on a product checkout.

## Run the example

Run these commands from the Langwright workspace. With dependencies cached, add `--offline` after `--locked`.

```sh
cargo run --locked -q -p langwright-grammar -- consumers/folio/folio.lw
cargo run --locked -q -p langwright-grammar -- consumers/folio/folio.lw --emit | rustfmt --edition 2024
cargo run --locked -q -p langwright-folio -- tree < consumers/folio/fixtures/main.folio
cargo run --locked -q -p langwright-folio -- tree < consumers/folio/fixtures/broken.folio
cargo test --locked -p langwright-folio -p langwright-grammar
```

The validator returns a nonzero status and a file, line and reason on failure. The tree command prints kinds, half-open UTF-8 byte ranges and exact tokens. A broken document still produces a tree. Its reports go to stderr and set a failing exit status. Compare [the damaged input](consumers/folio/fixtures/broken.folio) with [the expected reports](consumers/folio/fixtures/broken.errors), which the test sorts before comparison.

## Start a new crate

Use Rust 1.96 or later. Depend on `langwright-grammar` at build time and `langwright-syntax` at runtime, both from this same checkout. These local APIs postdate the published revision. Copy [the build script](consumers/folio/build.rs) and change both filenames. It declares the grammar as a Cargo input and writes deterministic Rust into `OUT_DIR`. The host generator uses only the standard library. See the [manifest](consumers/folio/Cargo.toml) and [module inclusion](consumers/folio/src/lib.rs). The editor and source crates are optional.

For example, a calculator can start with this entire `calc.lw` file.

```text
start Sheet
token Plus +
token Semi ;
node Sheet = rows:Row+
node Row = value:Sum Semi
expr Sum = Number left:Plus
```

Include the emitted file and read the first operand.

```rust
#[allow(missing_docs, non_snake_case, non_camel_case_types)]
pub mod syntax {
    include!(concat!(env!("OUT_DIR"), "/calc.rs"));
}

fn main() {
    let parsed = syntax::parse("12 + 9; 4;").unwrap();
    assert!(parsed.issues.is_empty());
    let sheet = syntax::Sheet::cast(parsed.root).unwrap();
    let row = sheet.rows().next().unwrap();
    let sum = row.value().unwrap().value().unwrap();
    assert_eq!(sum.left().unwrap().atom().unwrap().text(), "12");
}
```

Use `Option` explicitly for editor inputs. The outer parse returns `None` only for text beyond Rowan's u32 address space. Missing syntax has a tree and issues. A required field can be absent on a recovered node.

## Grammar rules

Use one declaration per line. Separate terms with whitespace. Blank lines and lines beginning with `#` are ignored. Symbols start with an uppercase ASCII letter and use alphanumerics. Field names start with a lowercase ASCII letter and use lowercase letters, digits and underscores.

| Declaration | Meaning |
| --- | --- |
| `start Sheet` | One root node. The root can be empty and cannot be referenced by other rules. |
| `token Let let` | Match the complete word. A longer identifier such as `letter` stays a Word. |
| `token End </` | Longest matching punctuation literal wins. No quoting or escapes. |
| `nesting 96` | Optional nesting limit from 1 to 128, counting active rules, named field nodes and pending infix operators. Defaults to 64. |
| `quoted Text "` | Opt into a double-quoted token. The terminal name is chosen by the grammar. |
| `node Pair = first:Word Equal second:Word` | A sequence. Unlabelled punctuation remains in the tree. Each label generates an accessor. |
| `choice Item = Pair \| Note` | Predict from one significant token. Read the active branch using `as_Pair()` or `as_Note()`. |
| `expr Sum = Atom left:Plus,Minus left:Times right:Power` | Levels run from loose to tight. Each level states associativity. Read `value()`, then `atom()` or `left()`, `operator()` and `right()`. |
| `recover Sheet.rows before End` | Stop skipping damaged input before End even if End is outside the inferred following set. The caller decides how to consume it. |

Use `?`, `*` and `+` on a symbol for optional, zero-or-more and one-or-more. Factor a sequence or alternative into a named rule before quantifying it. Repeated fields yield iterators. Single fields yield options. Named slots have their own nodes, so two fields of the same kind retain distinct identities when one is absent. A checked cast selects the inner syntax. Slot nodes are visible when inspecting the lossless tree.

The scanner groups whitespace as trivia. Word starts with an alphabetic scalar or underscore and continues with alphanumeric scalars or underscores. Number is ASCII digits. An unknown scalar consumes its UTF-8 bytes and becomes Error. Whitespace is preserved. Eof is a sentinel. Kinds are local to one generated grammar and their numeric values are unsuitable for persistence.

A grammar can declare one double-quoted terminal. For example,
`quoted Text "` allows `choice Atom = Word | Number | Text`. The token
includes the delimiters and retains every source byte. A backslash protects
the following scalar from ending the token. The first unescaped closing
quote ends it. A raw CR, LF or end of input ends an unfinished token, even
after a backslash. The line break stays available to the surrounding
grammar. Validate the closing quote and decode escapes in the consumer.
A punctuation token starting with `"` conflicts with the quoted terminal.
Grammars without this declaration keep their existing scanner.

The compiler computes possible first tokens and following tokens through rule references. It rejects ambiguous choices and quantified boundaries, duplicate fields or literals, left recursion, non-root rules that can succeed without consuming input, unreachable rules and recursion without a finite base case. For example, `node Sheet = Word? Word` fails because the first Word could belong to either position. Factor the common prefix or introduce a delimiter. [Diagnostic tests](crates/langwright-grammar/tests/validation.rs) give more examples.

## Recovery and editor checks

A missing token leaves the next token untouched. Repetition skips damaged spans into Error nodes until another item, a following token, an explicit boundary or EOF. No recovery synthesises source bytes. The generated runtime bounds syntax reports at 64, active nesting at 64 by default including slots and pending operators, and infix operators at 128 per chain. A limit stops parsing and preserves the remaining bytes. These are initial toolkit policies. Languages needing their own limits can use the lower-level parser interfaces.

[The workflow tests](consumers/folio/tests/workflow.rs) check every character prefix of the examples, Unicode substitutions, deep inputs, associativity and malformed siblings. They also navigate across a supplementary Unicode scalar using UTF-16 positions, repair a closing tag, apply an edit and reject the previous revision's fix. Folio rebuilds syntax on edits. It exposes editor operations in process. No LSP server or GUI is required.

For host-dependent semantics, see the independent [headless fragment](consumers/headless/tests/fragment.rs). It compares handwritten and generated productions, tracks a declaration independently of the resident parse and maps a backend report through a revision-checked listing. [Source and query examples](README.md#start-here) cover reuse and cancellation.

## When the grammar is insufficient

This first notation has one lexical mode and predictive, named rules. It omits regexes, grouped inline alternatives, contextual predicates, literal escapes and prefix or postfix declarations. The example's tags accept word content and bindings. It does not define an HTML or UI language. Use [Rust production hooks](README.md#sharing-grammar-rules-across-parsers) for custom scanners, contextual rules and fallible values. The [shared precedence driver](crates/langwright-syntax/src/precedence.rs) lets a borrowed AST parser own primary expressions, comparison checks and reductions. Generated parsers use that same driver with Rowan checkpoints. Handwritten parsers that rewind can use [journal recovery](README.md#adapting-a-parser-that-rewinds).

## Bounded entries and supplied tokens

Declare `entry Expr` to export a rule beside the implicit start entry. Entries can also
be independent roots. Fence in the host first, including any host escape rules.
Pass only the body slice, even when using the generated scanner.

```rust,ignore
let body = &host[begin..end];
let parsed = syntax::parse_entry(syntax::ParseEntry::Expr, body, None,
    &|| cx.checkpoint().is_err())?;
```

All offsets are relative to this slice. Add `begin` once when projecting onto the
original revision. Trailing syntax is an issue within the slice. The scanner and
recovery cannot see a following delimiter. The old `parse` uses the start entry
with scanning and no cancellation.

A host can pass `Some(&tokens)` instead. Supply `predict::Lexeme { kind, bytes }`
in order, covering all UTF-8 bytes exactly once. Use Space for trivia, Error for
invalid physical tokens and an empty range at the current boundary for a virtual
terminal. Multiple virtuals at one boundary keep their order. Omit Eof.
The parser checks coverage and terminal kinds, trusts classification and copies
spelling from the slice. InvalidToken identifies the bad index or the stream
length for incomplete coverage. For custom word boundaries use `compile_with`
with two Rust predicate paths. Start characters must also be continuations.
Prefix and infix uses may share a terminal when prediction is unambiguous.

Branch on IssueKind, rule, enclosing field and `expected.matches(&[...])`.
Only Missing supplies an insertion anchor. The offending bytes may still span
a real token. Wording and expectation order are presentation details. Kinds
belong to this grammar revision. See [entry tests](consumers/folio/tests/entries.rs).

A true checkpoint discards the parse with ParseError::Cancelled. Generated scanners
poll within long tokens, and the runtime polls while validating, looking ahead,
consuming and draining. Host token production needs its own checkpoints. This is
cooperative cancellation, with no wall-clock guarantee. Shared jobs should use
their job cancellation signal and check revision validity before publication.
