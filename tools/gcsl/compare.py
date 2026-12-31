"""Run pinned GCSL2 against itself and an isolated Langwright candidate."""
import difflib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PIN = "cca8587edf3222c64ec5c3fdda52377f464b2738"
SUITES = [
    "-p", "gcsl2-engine", "-p", "gcsl2-diagnostics", "-p", "gcsl2-lsp",
    "-p", "gcsl2-syntax", "-p", "gcsl2", "-p", "gcsl2-cli",
    "--lib", "--test", "engine", "--test", "parse", "--test", "host",
    "--test", "lsp", "--test", "modules", "--test", "types", "--test", "cli",
]


def run(tree, *args, log=None):
    return subprocess.run(args, check=True, cwd=tree, text=True, stdout=log or subprocess.PIPE,
                          stderr=subprocess.STDOUT if log else None).stdout


def prepare(folder, name):
    tree = folder / name
    tree.mkdir()
    run(tree, "tar", "-xf", str(folder / "source.tar"))
    if name == "candidate":
        checkout = ROOT.parent / "gcsl"
        # Overlay only the migrated packages. In particular, do not include
        # unrelated local changes to the gcsl2 facade or learning materials.
        for crate in ("engine", "diagnostics", "syntax", "lsp", "gcsl2"):
            package = Path("crates") / (crate if crate == "gcsl2" else "gcsl2-" + crate)
            if crate == "gcsl2":
                for file in ("src/files.rs", "src/session.rs"):
                    shutil.copyfile(checkout / package / file, tree / package / file)
            else:
                shutil.rmtree(tree / package)
                shutil.copytree(checkout / package, tree / package)
        # Resolve sibling path dependencies from the original checkout.
        # Published Git pins remain untouched.
        manifest = tree / "crates/gcsl2-syntax/Cargo.toml"
        manifest.write_text(manifest.read_text().replace(
            '"../../../langwright/crates/langwright-syntax"',
            json.dumps(str(ROOT / "crates/langwright-syntax")),
        ))
        shutil.copyfile(checkout / "Cargo.lock", tree / "Cargo.lock")
    shutil.copyfile(HERE / "trace.rs", tree / "crates/gcsl2/examples/langwright_trace.rs")
    with (tree / "crates/gcsl2/Cargo.toml").open("a") as manifest:
        manifest.write(f'\n[dev-dependencies.trial-counter]\npath = {json.dumps(str(HERE / "counter"))}\n')
    run(tree, "cargo", "metadata", "--offline", "--format-version=1")
    # Observe both directions using the real CLI test client. Captured test
    # output is normally hidden. Only the focused rerun below exposes it.
    lsp = tree / "crates/gcsl2-cli/tests/lsp.rs"
    source = lsp.read_text().replace(
        "self.messages.recv_timeout(Duration::from_secs(10)).unwrap()",
        """let m = self.messages.recv_timeout(Duration::from_secs(10)).unwrap();
        println!("received {}", serde_json::to_string(&m).unwrap());
        m""",
    ).replace(
        "message.write(&mut self.stdin).unwrap();",
        """println!("sent {}", serde_json::to_string(&message).unwrap());
        message.write(&mut self.stdin).unwrap();""",
    )
    lsp.write_text(source)
    return tree


def capture(tree):
    log = tree / "test.log"
    print(f"Testing {tree.name}, see {log}", flush=True)
    with log.open("w") as out:
        run(tree, "cargo", "test", "--locked", "--offline", *SUITES, "--",
            "--test-threads=2", log=out)
    passed = sorted(re.findall(r'^test (.+) \.\.\. ok$', log.read_text(), re.M))
    if not passed:
        raise RuntimeError("Missing test results")
    print(f"{len(passed)} tests passed", flush=True)
    run(tree, "cargo", "build", "--locked", "--offline", "-p", "gcsl2",
        "--features", "count-computations", "--example", "langwright_trace")
    with (tree / "trace.log").open("w") as out, (tree / "metrics.log").open("w") as err:
        subprocess.run(["target/debug/examples/langwright_trace"], cwd=tree, check=True,
                       stdout=out, stderr=err)
    stream = run(tree, "cargo", "test", "--offline", "--locked", "-p", "gcsl2-cli",
                 "--test", "lsp", "--", "--exact", "--nocapture",
                 "quick_fixes_use_the_checked_version_and_disappear_after_an_edit")
    # Only the temporary directory differs. Keep versions, ranges and fixes.
    messages = [re.sub(r'file://[^"]*/tool[.]gcsls', 'file:///tool.gcsls', line)
                for line in stream.splitlines() if line.startswith(("sent ", "received "))]
    if not any("remove `mut`" in m and m.startswith("received ") for m in messages):
        raise ValueError("No quick fix observed")
    (tree / "protocol.log").write_text("\n".join(messages) + "\n")
    return passed + (tree / "trace.log").read_text().splitlines() + messages


def compare(expected, actual):
    if expected != actual:
        delta = difflib.unified_diff(expected, actual, "oracle", "candidate", lineterm="")
        raise ValueError("\n".join(delta))


def check_detector(trace):
    for category in ("label", "role", "dependency", "effect"):
        altered = trace.copy()
        i = next(i for i, line in enumerate(trace) if line.startswith(category + " "))
        if category == "effect":
            if not trace[i + 1].startswith("effect ") or trace[i] == trace[i + 1]:
                raise ValueError("Expected two distinguishable effects")
            altered[i:i + 2] = reversed(trace[i:i + 2])
        elif category == "label":
            altered[i] = trace[i].replace("needs an expression", "needs a type")
        elif category == "role":
            altered[i] = trace[i].replace("Function", "Parameter")
        else:
            counts = json.loads(trace[i].removeprefix("dependency "))
            del counts["Parsed"]
            altered[i] = "dependency " + json.dumps(counts)
        try:
            compare(trace, altered)
        except ValueError:
            continue
        raise ValueError(f"Undetected change in {category}")


def main():
    os.environ.update(CARGO_BUILD_JOBS="2", CARGO_INCREMENTAL="0",
                      CARGO_PROFILE_DEV_DEBUG="0", CARGO_PROFILE_TEST_DEBUG="0")
    os.environ.pop("CARGO_TARGET_DIR", None)
    (ROOT / "target").mkdir(exist_ok=True)
    folder = Path(tempfile.mkdtemp(dir=ROOT / "target", prefix="gcsl-"))
    print(folder, flush=True)
    run(ROOT, "git", "-C", str(ROOT.parent / "gcsl"), "archive",
        "--output", str(folder / "source.tar"), PIN)
    (folder / "inputs.txt").write_text(PIN + "\n" + run(ROOT, "rustc", "-vV") +
                                       run(ROOT, "cargo", "-V"))
    expected = capture(prepare(folder, "oracle"))
    check_detector(expected)
    compare(expected, capture(prepare(folder, "candidate")))
    print("Matched test names and observations. All four mutations detected.")


if __name__ == "__main__":
    main()
