//! Generate the reference language from its grammar.
fn main() {
    let path = "folio.lw";
    println!("cargo:rerun-if-changed={path}");
    let grammar = std::fs::read_to_string(path).unwrap();
    let rust = langwright_grammar::compile(&grammar).unwrap_or_else(|e| panic!("{path}:{e}"));
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("folio.rs"), rust).unwrap();
}
