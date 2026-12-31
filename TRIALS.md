# Foundation trial · 31 December 2026

The local GCSL2 workspace now uses the four Langwright crates by default. Medigra and WML are untouched. This record covers the local migration only. The original foundation trial is retained below for comparison.

## Local adoption

The [comparison driver](tools/gcsl/compare.py) used the pin and toolchain below. After the query and source adaptation, a standalone comparison of the handwritten GCSL2 lexer and parser using the shared token, cursor, builder and index passed all 827 selected tests on each side and matched the session and protocol observations. This preceded migration of the import rules.

The final comparison used fresh archives and the actual migrated packages together with the Session and file-query changes. It excluded unrelated local changes to the public facade and learning guide. Both sides linked the same test-only allocation counter. The interrupted disk-hold run is excluded.

| Evidence | Observation |
| --- | --- |
| Differential tests | 827 passing test names matched on each side. All four mutation controls failed comparison as intended. |
| Syntax and program replay | 5,943 matching output lines. The driver reconstructed every byte at 283 UTF-8 prefix boundaries across six samples, comparing tokens, trees with trivia, recovery diagnostics, import enumeration and flags. The same twelve script and module requests as below matched. |
| Protocol | All 18 messages matched after temporary URI normalization. |
| Allocation probe | Both unchanged requests recorded zero allocator calls on both sides. Cold script analysis requested 7,778,183 bytes on the oracle and 7,778,475 on the candidate. Cold module analysis requested 3,840,626 and 3,840,798 respectively. These are single-run gross requested sizes including reallocations, with no subtraction for frees. Timings include instrumentation. |
| Langwright | 36 workspace tests passed, including concurrent resident readers, queue cancellation and a malformed sequential edit. Strict Clippy and documentation checks passed. |
| Editor reuse | [Shared syntax test](https://github.com/gcslang/gcsl/blob/main/crates/gcsl2/tests/shared_syntax.rs) checked pointer identity of a malformed editor tree across two sessions with nonzero file numbers, diagnostic equality against a fresh parse, replacement and clearing. |

### Local workspace verification

2,445 default tests passed across split runs (1,672 in gcsl2 and 773 in the other packages), including optimized stack checks, generated malformed inputs and scaling. The one ignored Bubblewrap artifact test passed separately outside the outer sandbox after its namespace creation failed inside.

The first workspace invocation used an absolute target path containing a literal `..`. Eight CLI protocol tests failed, including a mismatch between the temporary file URI and its normalized spelling. Using a canonical target path and rerunning the other seven packages passed all 38 CLI protocol cases. No server or test expectations were changed. Use a canonical path for `CARGO_TARGET_DIR`, disable incremental compilation and set `CARGO_PROFILE_TEST_DEBUG=0` and `CARGO_PROFILE_DEV_DEBUG=0` to bound disk use. The optimized stack test manages a separate release directory.

### Ownership and rollback

The GCSL2 engine facade re-exports Langwright. Diagnostics retain program-local file numbers, source maps and terminal rendering. GCSL2 uses generated kinds, punctuation and word classification, import item and name productions, and typed name and alias accessors. The lexer keeps its contextual range exception, string and interpolation stack, comment rules, numeric scanning and backtick repair. The parser retains contextual import lists and paths, precedence, declarations, depth accounting and error policy. These rules depend on language-specific lookahead, recovery or stack guarantees. Prepared trees still take the existing prelude path.

Editor requests use shared position conversion, batch application and serial dispatch. The language server owns URI handling, responses, watcher policy and worker lifetime. The tracked text query remains authoritative. The optional per-path buffer supplies a tree only on exact text equality and releases the map lock before parsing. Each document has one lazy tree shared between syntax-only requests and sessions. One changed file may still require a full reparse.

The [independent fragment](consumers/headless/tests/fragment.rs) exercises two scanner modes, a host expression hook, prefix recovery, declaration invalidation and a revision-bound listing location. Rust macros currently generate a bounded subset of the proposed grammar. A standalone grammar compiler, automatic recovery analysis, multi-file source maps and production performance qualification remain future work.

Use the pre-migration GCSL2 pin as an independent checkout to reproduce or fall back. Keep that reference for at least one release cycle. If parity breaks, revert the migration as a unit including manifests and lockfile while preserving unrelated work. The trial used sibling paths. Published GCSL2 manifests should pin the Git revision.

## Original foundation trial

## Inputs

- Linux x86-64, rustc 1.96.0 (`ac68faa20`), Cargo 1.96.0. Local Langwright 0.1.0 working tree. Reproduction steps are in the [README](README.md#gcsl2-parity).
- GCSL2 `cca8587edf3222c64ec5c3fdda52377f464b2738` after the six fixes on `fix/docs-findings`. Both sides start from a Git archive of that commit. Local edits are excluded. The earlier survey at `9bc1d1a9bdaf` predates the fixes. The engine, diagnostic crate and LSP line index did not change between these revisions.
- [Comparison driver](tools/gcsl/compare.py) with offline dependencies, two build jobs, two test threads, no incremental compilation and no debug symbols. The oracle uses the original GCSL2 libraries. The candidate substitutes Langwright's query crate and diagnostic types parameterised by the original GCSL2 span. Both use the same test-only observation code.

## Observations

| Check | Observed |
| --- | --- |
| Langwright | 31 tests passed. These include 22 inherited engine tests, a registered-waiter cancellation test and eight independent consumer tests. Formatting, strict Clippy and documentation checks passed. |
| Selected GCSL2 tests | 827 passed on each side with matching test names. This includes module and type regressions from the merge, CLI, LSP, engine, parser snapshots, session reuse and host ordering. |
| [Session replay](tools/gcsl/trace.rs) | 166 lines matched across the two builds, including symbols, diagnostic labels and rendering, call sites, hints, computation counts and ordered host effects. Twelve requests covered one standalone script and one two-file module, each with a cold request, unchanged request, body edit, syntax error, name error and repair. |
| Reuse | Both unchanged requests reported zero new question computations. Each of the eight changed requests recorded one parse and one definition check. These counts apply to this fixture only. |
| Protocol | All 18 messages of a real CLI quick-fix exchange matched after normalising the temporary document URI. The fix addressed version 7. Editing to version 8 removed the warning and the stale fix. |
| Comparison controls | Changing a label, substituting a symbol role, removing the recorded parse count or reversing the two host effects caused comparison failure. The checks mutate captured observations, not production compiler code. |

## Boundaries

F0 has an executable baseline. The harness records unoptimised phase timings and retained source byte counts. Full allocation accounting, workload qualification and performance targets remain open.

F1 exercises the extracted engine through the compatibility facade and the independent [package consumer](consumers/headless/tests/package.rs). Staged updates need exclusive access. Old answers can outlive read leases. A host still has to recheck publication stamps and external inputs. Cancellation is cooperative.

F2 exercises the generic diagnostic model on the candidate. [Source tests](consumers/headless/tests/source.rs) cover independent UTF-8 and UTF-16 coordinates, edits around CRLF, stale read dependencies and attaching relative reports to matching text. [The combined consumer](consumers/headless/tests/revisions.rs) checks that relocating a diagnostic preserves a reusable semantic check. The default GCSL2 source map, renderer and LSP line conversion remain in place. In particular, GCSL2 clamps long columns while the new checked API rejects them. Preserve the protocol behaviour when adapting that boundary.
