use super::{Grammar, Names};
use std::fmt::Write;

fn kinds(set: &Names) -> String {
    set.iter().map(|n| format!("K::{n},")).collect()
}
fn read(g: &Grammar, s: &str) -> String {
    if g.terminal(s) {
        format!("p.expect(K::{s})")
    } else {
        format!("read_{s}(p)")
    }
}

pub(super) fn rust(g: &Grammar, start_pred: &str, continue_pred: &str) -> String {
    let mut out = String::from(
        r#"
use langwright_syntax::{self as lw, rowan, predict::{Grammar,Parser}, precedence::Binding as BindingPower};
lw::kinds!{ Kind, ALL; Space, Error, Eof, Word, Number, Binary,
"#,
    );
    let mut words = String::new();
    let mut punctuation = String::new();
    for (name, literal) in &g.tokens {
        write!(out, "{name},").unwrap();
        let first = literal.chars().next().unwrap();
        let dst = if first.is_alphabetic() || first == '_' {
            &mut words
        } else {
            &mut punctuation
        };
        write!(dst, "{literal:?}=>K::{name},").unwrap();
    }
    if let Some(name) = &g.quoted {
        write!(out, "{name},").unwrap();
    }
    for (name, r) in &g.rules {
        write!(out, "{name},").unwrap();
        for p in &r.parts {
            if let Some(f) = &p.field {
                write!(out, "Slot_{name}_{f},").unwrap();
            }
        }
    }
    out.push_str(
        r#"}
use Kind as K;
#[derive(Clone,Copy,Debug,PartialEq,Eq,Hash,Ord,PartialOrd)]
pub enum Language {}
impl rowan::Language for Language {
    type Kind=K;
    fn kind_to_raw(k:K)->rowan::SyntaxKind {rowan::SyntaxKind(k as u16)}
    fn kind_from_raw(k:rowan::SyntaxKind)->K {ALL[k.0 as usize]}
}
pub type Node=rowan::SyntaxNode<Language>;
pub type Token=rowan::SyntaxToken<Language>;
type P<'s>=Parser<'s,Language>;
"#,
    );
    if !punctuation.is_empty() {
        writeln!(
            out,
            "lw::literals!{{ punctuation -> K {{ {punctuation} }} }}"
        )
        .unwrap();
    }
    out.push_str(
        r#"
impl Grammar for Language {
    const EOF:K=K::Eof;
    const ERROR:K=K::Error;
    const SPACE:K=K::Space;
"#,
    );
    if let Some(limit) = g.nesting {
        writeln!(out, "    const NESTING_LIMIT:usize={limit};").unwrap();
    }
    let mut terminals = vec!["Space", "Error", "Number", "Word"];
    terminals.extend(g.tokens.keys().map(String::as_str));
    terminals.extend(g.quoted.as_deref());
    let pattern = terminals
        .iter()
        .map(|t| format!("K::{t}"))
        .collect::<Vec<_>>()
        .join("|");
    writeln!(out, "fn terminal(k:K)->bool{{matches!(k,{pattern})}}").unwrap();
    writeln!(
        out,
        r#"fn scan(text:&str)->lw::Token<K>{{ Self::scan_checked(text,&||false).unwrap() }}
    fn scan_checked(text:&str,cancel:&dyn Fn()->bool)->Option<lw::Token<K>>{{
        let prefix=|test:fn(char)->bool|{{
            for (i,(at,ch)) in text.char_indices().enumerate(){{
                if i%256==255 && cancel(){{return None}}
                if !test(ch){{return Some(at)}}
            }}
            Some(text.len())
        }};
        let c=text.chars().next().unwrap();
        let (kind,len)=if c.is_whitespace(){{
            (K::Space,prefix(char::is_whitespace)?)
        }}else if {start_pred}(c)||c=='_'{{
            let n=prefix(|x|{continue_pred}(x)||x=='_')?;
            assert!(n>0,"identifier start must be a continuation");
            (lw::words!{{&text[..n];
"#
    )
    .unwrap();
    out.push_str(&words);
    out.push_str(
        r#"_=>K::Word},n)
        }else if c.is_ascii_digit(){
            (K::Number,prefix(|x|x.is_ascii_digit())?)
        }else{
"#,
    );
    if let Some(name) = &g.quoted {
        // Preserve the spelling for the host to validate. Even an unfinished
        // literal consumes its opener and leaves the next line for recovery.
        writeln!(
            out,
            r#"            if c == '"' {{
                let mut len = 1;
                let mut escaped = false;
                for (i,ch) in text[1..].chars().enumerate() {{
                    if i%256==255 && cancel(){{return None}}
                    if matches!(ch, '\r' | '\n') {{ break; }}
                    len += ch.len_utf8();
                    if !escaped && ch == '"' {{ break; }}
                    escaped = !escaped && ch == '\\';
                }}
                return Some(lw::Token{{kind:K::{name},len:len as u32}});
            }}"#
        )
        .unwrap();
    }
    if !punctuation.is_empty() {
        out.push_str("if let Some(t)=punctuation(text){return Some(t);}");
    }
    out.push_str(
        r#"
            (K::Error,c.len_utf8())
        };
        Some(lw::Token{kind,len:len as u32})
    }
}
pub struct Syntax {
    pub root: Node,
    pub issues:Vec<lw::predict::Issue<K>>,
}
"#,
    );
    let root = &g.root;
    let entries = std::iter::once(root)
        .chain(g.entries.keys())
        .collect::<Vec<_>>();
    out.push_str("#[derive(Clone,Copy,Debug)] pub enum ParseEntry {");
    for name in &entries {
        write!(out, "{name},").unwrap();
    }
    writeln!(out,"}} pub fn parse(text:&str)->Option<Syntax>{{parse_entry(ParseEntry::{root},text,None,&||false).ok()}}").unwrap();
    out.push_str("pub fn parse_entry(entry:ParseEntry, text:&str, tokens:Option<&[lw::predict::Lexeme<K>]>, cancel:&dyn Fn()->bool)->Result<Syntax,lw::predict::ParseError>{let (tree,issues)=match entry {");
    for name in entries {
        writeln!(
            out,
            "ParseEntry::{name}=>P::entry(text,K::{name},tokens,cancel,body_{name}),"
        )
        .unwrap();
    }
    out.push_str("}?;Ok(Syntax{root:Node::new_root(tree),issues})}\n");
    for (name, r) in &g.rules {
        if r.form != "expr" {
            continue;
        }
        let atom = &r.parts[0].symbol;
        let (ty, cast) = if g.terminal(atom) {
            (
                "Token",
                format!("self.0.clone().into_token().filter(|t|t.kind()==K::{atom})"),
            )
        } else {
            (
                atom.as_str(),
                format!("self.0.clone().into_node().and_then({atom}::cast)"),
            )
        };
        let ops = r
            .ops
            .keys()
            .map(|k| format!("K::{k}"))
            .collect::<Vec<_>>()
            .join("|");
        writeln!(out,r#"
#[derive(Clone,Debug)]
pub struct Part_{name}(rowan::SyntaxElement<Language>);
impl {name} {{
    pub fn value(&self)->Option<Part_{name}> {{
        self.0.children_with_tokens().find_map(Part_{name}::cast)
    }}
}}
impl Part_{name} {{
    fn cast(n:rowan::SyntaxElement<Language>)->Option<Self>{{
        matches!(n.kind(),K::Binary|K::{atom}).then_some(Self(n))
    }}
    pub fn atom(&self)->Option<{ty}>{{ {cast} }}
    pub fn operator(&self)->Option<Token>{{
        let n=self.0.as_node().filter(|n|n.kind()==K::Binary)?;
        n.children_with_tokens().filter_map(|e|e.into_token()).find(|t|matches!(t.kind(),{ops}))
    }}
    pub fn left(&self)->Option<Self>{{
        let op=self.operator()?;
        self.0.as_node()?.children_with_tokens().take_while(|n|n.as_token()!=Some(&op)).find_map(Self::cast)
    }}
    pub fn right(&self)->Option<Self>{{
        let op=self.operator()?;
        self.0.as_node()?.children_with_tokens().skip_while(|n|n.as_token()!=Some(&op)).skip(1).find_map(Self::cast)
    }}
}}
"#).unwrap();
    }
    for (name, r) in &g.rules {
        writeln!(
            out,
            "// grammar line {}\n#[derive(Clone,Debug)] pub struct {name}(Node);
impl {name} {{
    pub fn cast(node:Node)->Option<Self>{{(node.kind()==K::{name}).then_some(Self(node))}}
    pub fn syntax(&self)->&Node{{&self.0}}",
            r.line
        )
        .unwrap();
        for part in &r.parts {
            let s = &part.symbol;
            let field = if let Some(f) = &part.field {
                f.clone()
            } else if r.form == "choice" {
                format!("as_{s}")
            } else {
                continue;
            };
            let (ty, extract) = if g.terminal(s) {
                (
                    "Token",
                    format!(
                        "n.children_with_tokens().filter_map(|t|t.into_token()).find(|t|t.kind()==K::{s})"
                    ),
                )
            } else {
                (s.as_str(), format!("n.children().find_map({s}::cast)"))
            };
            let values = if r.form == "choice" {
                format!("{{let n=&self.0; {extract}}}")
            } else {
                let iter = format!(
                    "self.0.children().filter(|n|n.kind()==K::Slot_{name}_{field}).filter_map(|n|{extract})"
                );
                if part.repeated() {
                    iter
                } else {
                    format!("{iter}.next()")
                }
            };
            let ret = if part.repeated() {
                format!("impl std::iter::Iterator<Item={ty}> + '_")
            } else {
                format!("Option<{ty}>")
            };
            writeln!(out, "pub fn r#{field}(&self)->{ret}{{ {values} }}").unwrap();
        }
        out.push_str("}\n");
        if name != root {
            writeln!(
                out,
                "#[inline(always)] fn read_{name}(p:&mut P<'_>){{p.node(K::{name},body_{name});}}"
            )
            .unwrap();
        }
        writeln!(out, "fn body_{name}(p:&mut P<'_>){{").unwrap();
        match r.form.as_str() {
            "choice" => {
                out.push_str("match p.current(){");
                for part in &r.parts {
                    let first = &g.first[&part.symbol];
                    let pattern = first
                        .iter()
                        .map(|k| format!("K::{k}"))
                        .collect::<Vec<_>>()
                        .join("|");
                    writeln!(out, "{pattern}=>{},", read(g, &part.symbol)).unwrap();
                }
                writeln!(out, "_=>p.missing(&[{}])}}", kinds(&g.first[name])).unwrap();
            }
            "expr" => {
                let atom = read(g, &r.parts[0].symbol);
                writeln!(out, "p.infix(K::Binary,|p|{atom},|k|match k{{").unwrap();
                for (op, (assoc, level)) in &r.ops {
                    let dir = if assoc == "left" { "Left" } else { "Right" };
                    writeln!(out, "K::{op}=>Some(BindingPower::{dir}({level})),").unwrap();
                }
                out.push_str("_=>None});");
            }
            _ => {
                for (i, part) in r.parts.iter().enumerate() {
                    let s = &part.symbol;
                    let mut action = read(g, s);
                    if let Some(f) = &part.field {
                        writeln!(out, "p.in_field(K::Slot_{name}_{f},|p|{{").unwrap();
                        action = format!("p.slot(K::Slot_{name}_{f},|p|{action})");
                    }
                    let first = kinds(&g.first[s]);
                    match part.quant {
                        '*' | '+' => {
                            let mut stop=g.suffix(&r.parts[i+1..],name);
                            if let Some(f)=&part.field && let Some((_,sync))=g.recovery.get(&format!("{name}.{f}")){
                                stop.extend(sync.iter().cloned());
                            }
                            writeln!(out,"p.repeat(&[{first}], &[{}], {}, |p|{action});",kinds(&stop),part.quant=='+').unwrap();
                        }
                        '?' => writeln!(out,"if [{first}].contains(&p.current()){{{action};}}").unwrap(),
                        _ if !g.terminal(s) => writeln!(out,"if [{first}].contains(&p.current()){{{action};}}else{{p.missing(&[{first}]);}}").unwrap(),
                        _ => writeln!(out,"{action};").unwrap(),
                    }
                    if part.field.is_some() {
                        out.push_str("});");
                    }
                }
            }
        }

        out.push_str("}\n");
    }
    out
}
