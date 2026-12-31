//! Grammar declarations expand directly to Rust. No runtime grammar interpreter.

/// Declare stable, ordered token and node discriminants and their inverse table.
#[macro_export]
macro_rules! kinds {
    ($name:ident, $table:ident; $($(#[$meta:meta])* $kind:ident,)*) => {
        /// The kind of a token or node.
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
        #[repr(u16)]
        #[allow(missing_docs, reason = "each kind is named for what it is")]
        pub enum $name {
            $($(#[$meta])* $kind,)*
        }
        const $table: &[$name] = &[$($name::$kind,)*];
    };
}

/// Classify a complete word after language-specific boundary detection.
#[macro_export]
macro_rules! words {
    ($word:expr; $($literal:literal => $kind:expr,)* _ => $fallback:expr $(,)?) => {{
        #[deny(unreachable_patterns)]
        match $word { $($literal => $kind,)* _ => $fallback }
    }};
}

/// Generate a longest-prefix scanner for one lexical mode. Callers handle
/// transitions, unmatched input and any contextual exceptions.
#[macro_export]
macro_rules! literals {
    ($name:ident -> $kind:ty { $($text:literal => $value:expr,)+ }) => {
        fn $name(input:&str)->Option<$crate::Token<$kind>> {
            const _: () = {
                $(assert!(!$text.is_empty());)+
            };
            #[deny(unreachable_patterns)]
            let _unique = |word:&str| match word { $($text => true,)+ _=>false };
            let mut length=0;
            let mut best=None;
            $(if $text.len()>length && input.starts_with($text) {
                length=$text.len();
                best=Some($value);
            })+
            best.map(|kind| $crate::Token{kind,len:length as u32})
        }
    }
}

/// Generate recursive descent methods inside a parser impl. Each clause
/// emits one balanced node, consumes a token, invokes a rule/hook, or
/// chooses a sequence by lookahead. Recovery hooks control synchronization.
/// No implicit repetition or backtracking.
#[macro_export]
macro_rules! productions {
    ($($(#[$meta:meta])* fn $rule:ident { $($op:ident $args:tt)* })+) => {
        $($(#[$meta])* fn $rule(&mut self) {
            $($crate::productions!(@step self $op $args);)*
        })+
    };
    (@step $p:ident node ($kind:expr, { $($op:ident $args:tt)* })) => {{
        $p.start($kind);
        $($crate::productions!(@step $p $op $args);)*
        $p.finish();
    }};
    (@step $p:ident call ($hook:ident)) => { $p.$hook() };
    (@step $p:ident take ($n:literal)) => { for _ in 0..$n { $p.bump(); } };
    (@step $p:ident optional ($kind:expr, { $($op:ident $args:tt)* })) => {
        if $p.current()==$kind {
            $p.bump();
            $($crate::productions!(@step $p $op $args);)*
        }
    };
    (@step $p:ident expect ($kind:expr, $missing:ident)) => {
        if $p.current()==$kind { $p.bump(); } else { $p.$missing(); }
    };
    (@step $p:ident choose ($test:ident, { $($a:ident $x:tt)* }, { $($b:ident $y:tt)* })) => {
        if $p.$test() { $($crate::productions!(@step $p $a $x);)* }
        else { $($crate::productions!(@step $p $b $y);)* }
    };
}

/// Generate fallible typed views for direct children by occurrence.
/// Use distinct node kinds when omitted earlier fields must retain a slot.
#[macro_export]
macro_rules! children {
    ($($(#[$meta:meta])* $field:ident: $child:ident[$n:literal],)+) => {
        $($(#[$meta])* pub fn $field(&self) -> Option<$child> {
            self.0.children().filter_map($child::cast).nth($n)
        })+
    };
}
