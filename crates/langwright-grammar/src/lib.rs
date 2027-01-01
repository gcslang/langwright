//! Build-time Rust generation for predictive grammars. No target dependencies.
use std::collections::{BTreeMap as Map, BTreeSet as Set};
mod emit;
type Names = Set<String>;
type Sets = Map<String, Names>;
type Result<T> = std::result::Result<T, String>;

struct Part {
    field: Option<String>,
    symbol: String,
    quant: char,
}
impl Part {
    fn optional(&self) -> bool {
        matches!(self.quant, '*' | '?')
    }
    fn repeated(&self) -> bool {
        matches!(self.quant, '*' | '+')
    }
}
struct Rule {
    line: usize,
    form: String,
    parts: Vec<Part>,
    ops: Map<String, (String, usize)>,
}
#[derive(Default)]
struct Grammar {
    root: String,
    entries: Map<String, usize>,
    tokens: Map<String, String>,
    quoted: Option<String>,
    nesting: Option<usize>,
    rules: Map<String, Rule>,
    first: Sets,
    follow: Sets,
    recovery: Map<String, (usize, Names)>,
}
fn valid(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_uppercase())
        && name.chars().all(|c| c.is_ascii_alphanumeric())
        && !matches!(
            name,
            "Self"
                | "ALL"
                | "ParseEntry"
                | "Kind"
                | "Language"
                | "Syntax"
                | "Node"
                | "Token"
                | "Parser"
                | "Binary"
                | "Error"
                | "Space"
                | "Eof"
                | "Word"
                | "Number"
                | "Option"
                | "Some"
                | "None"
                | "Vec"
                | "String"
                | "Grammar"
                | "BindingPower"
                | "Output"
                | "Ok"
                | "Err"
                | "Result"
                | "P"
                | "K"
        )
}
fn field_ok(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c == '_' || c.is_ascii_digit())
        && !matches!(name, "self" | "super" | "crate" | "cast" | "syntax")
}
fn rule(line: usize, form: &str, body: &[&str]) -> Result<Rule> {
    let mut parts = Vec::new();
    let mut fields = Set::new();
    let mut ops = Map::new();
    for (i, &word) in body.iter().enumerate() {
        if form == "choice" && i % 2 == 1 {
            if word != "|" {
                return Err(format!("{line}: expected | before {word}"));
            }
            continue;
        }
        if form == "expr" && i > 0 {
            let (assoc, list) = word
                .split_once(':')
                .ok_or_else(|| format!("{line}: expected left:Op or right:Op"))?;
            if !matches!(assoc, "left" | "right") || i > u16::MAX as usize {
                return Err(format!("{line}: invalid operator level {word}"));
            }
            for op in list.split(',') {
                if ops.insert(op.into(), (assoc.into(), i)).is_some() {
                    return Err(format!("{line}: duplicate operator {op}"));
                }
            }
            continue;
        }
        let (field, atom) = if let Some((field, atom)) = word.split_once(':') {
            if !field_ok(field) || !fields.insert(field) {
                return Err(format!("{line}: invalid or duplicate field {field}"));
            }
            (Some(field.to_string()), atom)
        } else {
            (None, word)
        };
        let (symbol, quant) = if atom.ends_with(['?', '*', '+']) {
            (&atom[..atom.len() - 1], atom.chars().last().unwrap())
        } else {
            (atom, ' ')
        };
        if form != "node" && (field.is_some() || quant != ' ') {
            return Err(format!(
                "{line}: use a named node for a capture or repetition"
            ));
        }
        parts.push(Part {
            field,
            symbol: symbol.into(),
            quant,
        });
    }
    if (form == "choice" && (parts.len() < 2 || body.len().is_multiple_of(2)))
        || (form == "expr" && ops.is_empty())
    {
        return Err(format!("{line}: incomplete {form}"));
    }
    Ok(Rule {
        line,
        form: form.into(),
        parts,
        ops,
    })
}

/// Validate a grammar and emit deterministic Rust for inclusion in a module.
/// Errors start with a one-based grammar line. See the Folio consumer for notation.
pub fn compile(text: &str) -> Result<String> {
    compile_with(text, "char::is_alphabetic", "char::is_alphanumeric")
}

/// Generate with host identifier predicates (Rust paths of type fn(char) -> bool).
/// Underscore is always accepted. Keywords still match complete words.
pub fn compile_with(text: &str, start_pred: &str, continue_pred: &str) -> Result<String> {
    for path in [start_pred, continue_pred] {
        if !path.split("::").all(|part| {
            part.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        }) {
            return Err(format!("invalid predicate path {path}"));
        }
    }
    let mut g = Grammar::default();
    let mut declared = Map::new();
    let mut literals = Set::new();
    let mut start = 0;
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let words: Vec<_> = line.split_whitespace().collect();
        let [form, name, tail @ ..] = words.as_slice() else {
            return Err(format!("{n}: incomplete declaration"));
        };
        if *form == "start" && tail.is_empty() && start == 0 {
            g.root = name.to_string();
            start = n;
            continue;
        }
        if *form == "entry" {
            if !tail.is_empty() || g.entries.insert(name.to_string(), n).is_some() {
                return Err(format!("{n}: expected one unique entry rule"));
            }
            continue;
        }
        if *form == "nesting" {
            if !tail.is_empty() || g.nesting.is_some() {
                return Err(format!("{n}: expected a single nesting declaration"));
            }
            let limit = name
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=128).contains(n))
                .ok_or_else(|| format!("{n}: expected nesting limit from 1 to 128"))?;
            g.nesting = Some(limit);
            continue;
        }
        if *form == "recover"
            && let ["before", sync @ ..] = tail
            && !sync.is_empty()
        {
            if g.recovery
                .insert(
                    name.to_string(),
                    (n, sync.iter().map(|s| s.to_string()).collect()),
                )
                .is_some()
            {
                return Err(format!("{n}: duplicate recovery for {name}"));
            }
            continue;
        }
        if !valid(name) {
            return Err(format!("{n}: invalid or reserved name {name}"));
        }
        if let Some(old) = declared.insert(*name, n) {
            return Err(format!("{n}: {name} already defined at line {old}"));
        }
        match (*form, tail) {
            ("quoted", ["\""]) => {
                if g.quoted.is_some() {
                    return Err(format!("{n}: duplicate quoted delimiter"));
                }
                if g.tokens.values().any(|literal| literal.starts_with('"')) {
                    return Err(format!("{n}: quoted delimiter conflicts with a literal"));
                }
                g.quoted = Some(name.to_string());
            }
            ("token", [literal]) => {
                let first = literal.chars().next().unwrap();
                if first == '"' && g.quoted.is_some() {
                    return Err(format!(
                        "{n}: literal {literal} conflicts with quoted delimiter"
                    ));
                }
                if first.is_ascii_digit()
                    || ((first.is_alphabetic() || first == '_')
                        && !literal.chars().all(|c| c.is_alphanumeric() || c == '_'))
                {
                    return Err(format!(
                        "{n}: literal {literal} conflicts with Word or Number"
                    ));
                }
                if !literals.insert(*literal) {
                    return Err(format!("{n}: duplicate literal {literal}"));
                }
                g.tokens.insert(name.to_string(), literal.to_string());
            }
            ("node" | "choice" | "expr", ["=", body @ ..]) if !body.is_empty() => {
                g.rules.insert(name.to_string(), rule(n, form, body)?);
            }
            _ => return Err(format!("{n}: invalid {form} declaration")),
        }
    }
    if g.rules.get(&g.root).is_none_or(|r| r.form != "node") {
        return Err(format!("{}: start must name a node", start.max(1)));
    }
    g.validate()?;
    Ok(emit::rust(&g, start_pred, continue_pred))
}

impl Grammar {
    fn terminal(&self, s: &str) -> bool {
        matches!(s, "Word" | "Number")
            || self.tokens.contains_key(s)
            || self.quoted.as_deref() == Some(s)
    }
    fn suffix(&self, parts: &[Part], parent: &str) -> Names {
        let mut set = Names::new();
        for p in parts {
            set.extend(self.first[&p.symbol].iter().cloned());
            if !p.optional() {
                return set;
            }
        }
        set.extend(self.follow[parent].iter().cloned());
        set
    }
    fn validate(&mut self) -> Result<()> {
        let mut edges = Sets::new();
        let mut reachable = Names::from([self.root.clone()]);
        let mut variants =
            7 + self.tokens.len() + usize::from(self.quoted.is_some()) + self.rules.len();
        for name in self
            .tokens
            .keys()
            .chain(&self.quoted)
            .map(String::as_str)
            .chain(["Word", "Number"])
        {
            self.first.insert(name.into(), Names::from([name.into()]));
        }
        for (name, r) in &self.rules {
            let line = r.line;
            self.first.insert(name.clone(), Names::new());
            self.follow.insert(name.clone(), Names::new());
            if name != &self.root && r.parts.iter().all(Part::optional) {
                return Err(format!(
                    "{line}: nullable rule {name} cannot guarantee progress"
                ));
            }
            let mut leading = true;
            for p in &r.parts {
                let s = &p.symbol;
                if s == &self.root || !(self.terminal(s) || self.rules.contains_key(s)) {
                    return Err(format!(
                        "{line}: unknown or invalid reference {s} in {name}"
                    ));
                }
                if leading {
                    edges.entry(name.clone()).or_default().insert(s.clone());
                }
                if !p.optional() && r.form != "choice" {
                    leading = false
                }
                variants += usize::from(p.field.is_some());
            }
            for op in r.ops.keys() {
                if !self.tokens.contains_key(op) {
                    return Err(format!("{line}: expected literal operator, found {op}"));
                }
            }
        }
        if variants > 65536 {
            return Err("1: too many syntax kinds".into());
        }
        self.follow
            .get_mut(&self.root)
            .unwrap()
            .insert("Eof".into());
        for (name, line) in &self.entries {
            if name == &self.root || !self.rules.contains_key(name) {
                return Err(format!("{line}: invalid entry {name}"));
            }
            reachable.insert(name.clone());
            self.follow.get_mut(name).unwrap().insert("Eof".into());
        }
        // Eliminate resolved leading dependencies. Remaining cycles are left recursive.
        let mut done: Names = self
            .first
            .keys()
            .filter(|k| self.terminal(k))
            .cloned()
            .collect();
        while !edges.is_empty() {
            let Some(name) = edges
                .iter()
                .find(|(_, deps)| deps.is_subset(&done))
                .map(|(n, _)| n.clone())
            else {
                let mut name = edges.keys().next().unwrap();
                let mut seen = Set::new();
                while seen.insert(name) {
                    name = edges[name].iter().find(|s| !done.contains(*s)).unwrap();
                }
                return Err(format!(
                    "{}: left recursion through {name}",
                    self.rules[name].line
                ));
            };
            let set = edges
                .remove(&name)
                .unwrap()
                .iter()
                .flat_map(|s| self.first[s].iter().cloned())
                .collect();
            self.first.insert(name.clone(), set);
            done.insert(name);
        }
        // Consuming a leading token does not imply a rule has a base case.
        let mut productive = Names::new();
        loop {
            let before = productive.len();
            for (name, r) in &self.rules {
                let succeeds = |p: &Part| {
                    p.optional() || self.terminal(&p.symbol) || productive.contains(&p.symbol)
                };
                let finite = if r.form == "choice" {
                    r.parts.iter().any(succeeds)
                } else {
                    r.parts.iter().all(succeeds)
                };
                if finite {
                    productive.insert(name.clone());
                }
            }
            if before == productive.len() {
                break;
            }
        }
        if let Some((name, r)) = self.rules.iter().find(|(n, _)| !productive.contains(*n)) {
            return Err(format!("{}: no finite derivation for {name}", r.line));
        }
        for (path, (line, sync)) in &self.recovery {
            let part = path
                .split_once('.')
                .and_then(|(rule, field)| {
                    self.rules
                        .get(rule)?
                        .parts
                        .iter()
                        .find(|p| p.field.as_deref() == Some(field) && p.repeated())
                })
                .ok_or_else(|| format!("{line}: expected repeated field at {path}"))?;
            for k in sync {
                if !self.terminal(k) || self.first[&part.symbol].contains(k) {
                    return Err(format!("{line}: invalid recovery boundary {k} for {path}"));
                }
            }
        }
        loop {
            let mut changed = false;
            for (name, r) in &self.rules {
                if !reachable.contains(name) {
                    continue;
                }
                for (i, p) in r.parts.iter().enumerate() {
                    if self.terminal(&p.symbol) {
                        continue;
                    }
                    changed |= reachable.insert(p.symbol.clone());
                    let mut next = self.suffix(&r.parts[i + 1..], name);
                    if r.form != "node" {
                        next = self.follow[name].clone()
                    }
                    if p.repeated() {
                        next.extend(self.first[&p.symbol].iter().cloned())
                    }
                    next.extend(r.ops.keys().cloned());
                    let f = self.follow.get_mut(&p.symbol).unwrap();
                    let old = f.len();
                    f.extend(next);
                    changed |= f.len() != old;
                }
            }
            if !changed {
                break;
            }
        }
        for (name, r) in &self.rules {
            if !reachable.contains(name) {
                return Err(format!("{}: unreachable rule {name}", r.line));
            }
            let mut taken = Names::new();
            for (i, p) in r.parts.iter().enumerate() {
                let first = &self.first[&p.symbol];
                let conflict = if r.form == "choice" {
                    taken.clone()
                } else if p.quant != ' ' {
                    self.suffix(&r.parts[i + 1..], name)
                } else {
                    Names::new()
                };
                if let Some(k) = first.intersection(&conflict).next() {
                    return Err(format!(
                        "{}: ambiguous {name} on {k} at {}",
                        r.line, p.symbol
                    ));
                }
                taken.extend(first.iter().cloned());
            }
            for op in r.ops.keys() {
                if self.follow[name].contains(op) {
                    return Err(format!("{}: ambiguous operator {op} in {name}", r.line));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::compile;

    #[test]
    fn entries_extend_reachability_and_require_unique_rules() {
        let g = "start File\nnode File = Word\nnode Other = Number";
        assert!(compile(&format!("{g}\nentry Other")).is_ok());
        for bad in [
            "File",
            "Word",
            "Other Other",
            "Missing",
            "Other\nentry Other",
        ] {
            assert!(compile(&format!("{g}\nentry {bad}")).is_err());
        }
        assert!(
            super::compile_with(g, "x();", "y")
                .unwrap_err()
                .contains("predicate")
        );
    }

    #[test]
    fn nesting_is_bounded_and_opt_in() {
        let language = "start File\nnode File = Word";
        assert!(!compile(language).unwrap().contains("NESTING_LIMIT"));
        for limit in [1, 64, 96, 128] {
            let code = compile(&format!("nesting {limit}\n{language}")).unwrap();
            assert!(code.contains(&format!("const NESTING_LIMIT:usize={limit};")));
        }
        for invalid in ["0", "129", "-1", "12 extra", "96\nnesting 96"] {
            assert!(compile(&format!("nesting {invalid}\n{language}")).is_err());
        }
    }

    #[test]
    fn quoted_is_a_terminal_in_choices_captures_and_recovery() {
        let grammar = r#"start File
quoted Text "
token Semi ;
node File = words:Word* title:Text Semi values:Value*
choice Value = Text | Number
recover File.words before Text"#;
        let code = compile(grammar).unwrap();
        assert!(code.contains("p.expect(K::Text)"));
        assert!(code.contains("r#title(&self)->Option<Token>"));
        assert!(code.contains("r#as_Text(&self)->Option<Token>"));
        assert!(code.contains("return Some(lw::Token{kind:K::Text,"));
        assert_eq!(compile(grammar).unwrap(), code);
    }

    #[test]
    fn quoted_requires_one_double_quote_and_a_valid_name() {
        for declaration in [
            "quoted Text",
            "quoted Text '",
            "quoted Text \"\"",
            "quoted Text \\\"",
            "quoted Text \" extra",
            "quoted Word \"",
            "quoted text \"",
        ] {
            let error =
                compile(&format!("start File\n{declaration}\nnode File = Word")).unwrap_err();
            assert!(error.starts_with("2:"), "{declaration}: {error}");
        }
    }

    #[test]
    fn quoted_owns_every_literal_starting_with_a_double_quote() {
        for other in [
            "token Quote \"",
            "token Open \"{",
            "quoted Other \"",
            "token Text +",
        ] {
            let quoted = "quoted Text \"";
            for (a, b) in [(quoted, other), (other, quoted)] {
                let grammar = format!("start File\n{a}\n{b}\nnode File = Word");
                let error = compile(&grammar).unwrap_err();
                assert!(error.starts_with("3:"), "{grammar}: {error}");
            }
        }
    }

    #[test]
    fn ordinary_quote_tokens_keep_the_literal_scanner() {
        let code = compile("start File\ntoken Quote \"\nnode File = Quote").unwrap();
        assert!(code.contains("punctuation -> K"));
        assert!(!code.contains("let mut escaped"));
    }
}
