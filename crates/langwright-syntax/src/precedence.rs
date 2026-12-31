//! Precedence climbing shared by value-producing and lossless parsers.

/// Binding powers for one infix operator. Higher levels bind more tightly.
#[derive(Clone, Copy)]
pub enum Binding {
    /// Equal precedence groups to the left.
    Left(u16),
    /// Equal precedence groups to the right.
    Right(u16),
}

/// Language policy for [expression]. A shift consumes the operator and must
/// enforce the language's depth limit for right-associative chains.
pub trait InfixParser {
    /// An AST expression or a builder checkpoint.
    type Value;
    /// An operator and any source information needed for diagnostics.
    type Op: Copy;
    /// Host-owned failure, including cancellation or a resource limit.
    type Error;
    /// Consume a primary, including prefix/postfix syntax as appropriate.
    fn primary(&mut self) -> Result<Self::Value, Self::Error>;
    /// Observe the next operator without consuming it.
    fn operator(&self) -> Option<(Binding, Self::Op)>;
    /// Check chaining against the preceding operator at this recursion level.
    /// On success consume exactly one operator.
    fn shift(&mut self, previous: Option<Self::Op>, op: Self::Op) -> Result<(), Self::Error>;
    /// Combine two sides of an operator.
    fn reduce(
        &mut self,
        left: Self::Value,
        op: Self::Op,
        right: Self::Value,
    ) -> Result<Self::Value, Self::Error>;
}

/// Parse an infix expression and leave the first non-operator for the caller.
/// Left chains run in a loop. Tighter operators and right chains recurse.
pub fn expression<P: InfixParser>(parser: &mut P) -> Result<P::Value, P::Error> {
    fn climb<P: InfixParser>(p: &mut P, min: u32) -> Result<P::Value, P::Error> {
        let mut left = p.primary()?;
        let mut previous = None;
        while let Some((binding, op)) = p.operator() {
            let (level, right_min) = match binding {
                Binding::Left(n) => (u32::from(n), u32::from(n) + 1),
                Binding::Right(n) => (u32::from(n), u32::from(n)),
            };
            if level < min {
                break;
            }
            p.shift(previous, op)?;
            let right = climb(p, right_min)?;
            left = p.reduce(left, op, right)?;
            previous = Some(op);
        }
        Ok(left)
    }
    climb(parser, 0)
}
