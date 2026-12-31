//! Grammar author diagnostics and reproducibility.
use langwright_grammar::compile;

#[test]
fn errors_identify_the_grammar_line_and_witness() {
    for (body, site) in [
        (
            "node File = Missing",
            "2: unknown or invalid reference Missing",
        ),
        (
            "node File = name:Word name:Word",
            "2: invalid or duplicate field name",
        ),
        ("node File = Word? Word", "2: ambiguous File on Word"),
        (
            "node File = Thing*\nnode Thing = Word?",
            "3: nullable rule Thing",
        ),
        (
            "node File = Aaa\nnode Aaa = Bbb\nnode Bbb = Aaa",
            "left recursion",
        ),
        (
            "node File = Rec\nnode Rec = Word Rec",
            "no finite derivation",
        ),
        (
            "node File = Word\nnode Dead = Word",
            "3: unreachable rule Dead",
        ),
        (
            "node File = Item\nchoice Item = Word | Named\nnode Named = Word",
            "3: ambiguous Item on Word",
        ),
        (
            "node File = Word\ntoken Foo <\ntoken Bar <",
            "4: duplicate literal",
        ),
        (
            "node File = Word\nrecover File.items before Number",
            "3: expected repeated field",
        ),
        (
            "node File = items:Word*\nrecover File.items before Word",
            "3: invalid recovery boundary",
        ),
        (
            "node File = Expr\ntoken Add +\nexpr Expr = Word left:Add right:Add",
            "4: duplicate operator",
        ),
        (
            "node File = Part Word\nnode Part = Number Word*",
            "3: ambiguous Part on Word",
        ),
    ] {
        let error = compile(&format!("start File\n{body}")).unwrap_err();
        assert!(error.contains(site), "{error} should mention {site}");
    }
}

#[test]
fn output_depends_only_on_the_grammar() {
    let grammar = "start File\nnode File = words:Word+";
    let code = compile(grammar).unwrap();
    assert_eq!(compile(grammar).unwrap(), code);
    assert!(code.contains("Slot_File_words"));
}
