//! Port of `src/debugger/parser.c`.
//!
//! The lexer and the shunting-yard-style tree builder follow the C state
//! machine exactly, including its quirks (unknown `~` operators, an operator
//! with no left operand being reinterpreted as a unary operator, trailing
//! operators, and the `$segment:value` syntax). Evaluation walks the same tree
//! shape and uses the same 32-bit wrapping arithmetic.

/// An operator token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Operation {
    /// `=`
    Assign = 0,
    /// `+`
    Add,
    /// `-`
    Subtract,
    /// `*`
    Multiply,
    /// `/`
    Divide,
    /// `%`
    Modulo,
    /// `&`
    And,
    /// `|`
    Or,
    /// `^`
    Xor,
    /// `<`
    Less,
    /// `>`
    Greater,
    /// `==`
    Equal,
    /// `!=`
    NotEqual,
    /// `&&`
    LogicalAnd,
    /// `||`
    LogicalOr,
    /// `<=`
    LessEqual,
    /// `>=`
    GreaterEqual,
    /// Unary `-`
    Negate,
    /// `~`
    Flip,
    /// Unary `!`
    Not,
    /// `<<`
    ShiftLeft,
    /// `>>`
    ShiftRight,
    /// Unary `*`
    Dereference,
}

impl Operation {
    /// The precedence assigned by `_operatorPrecedence` in the C original.
    ///
    /// Higher values bind less tightly. This is not a conventional precedence
    /// scale: assignment has the largest value, so it is the loosest.
    #[must_use]
    pub fn precedence(self) -> i32 {
        match self {
            Operation::Assign => 14,
            Operation::Add | Operation::Subtract => 4,
            Operation::Multiply | Operation::Divide | Operation::Modulo => 3,
            Operation::And => 8,
            Operation::Or => 10,
            Operation::Xor => 9,
            Operation::Less
            | Operation::Greater
            | Operation::LessEqual
            | Operation::GreaterEqual => 6,
            Operation::Equal | Operation::NotEqual => 7,
            Operation::LogicalAnd => 11,
            Operation::LogicalOr => 12,
            Operation::Negate | Operation::Flip | Operation::Not | Operation::Dereference => 2,
            Operation::ShiftLeft | Operation::ShiftRight => 5,
        }
    }

    /// Whether the operator consumes only its right operand during evaluation.
    #[must_use]
    pub fn is_unary(self) -> bool {
        matches!(
            self,
            Operation::Negate | Operation::Flip | Operation::Not | Operation::Dereference
        )
    }
}

/// A lexed token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    /// A lexing error. The C original appends one at the end of a bad input.
    Error,
    /// A decimal, binary or hexadecimal literal.
    Uint(u32),
    /// A (possibly unknown) identifier. Stored as bytes, matching the C
    /// implementation's byte-oriented lexer.
    Identifier(Vec<u8>),
    /// An operator.
    Operator(Operation),
    /// `(`
    OpenParen,
    /// `)`
    CloseParen,
    /// The `$segment:` prefix.
    Segment(u32),
}

impl Token {
    /// The identifier bytes, if this is an identifier token.
    #[must_use]
    pub fn identifier(&self) -> Option<&[u8]> {
        match self {
            Token::Identifier(name) => Some(name),
            _ => None,
        }
    }

    /// The literal value of a [`Token::Uint`] or [`Token::Segment`].
    #[must_use]
    pub fn uint_value(&self) -> Option<u32> {
        match self {
            Token::Uint(value) | Token::Segment(value) => Some(*value),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LexState {
    Error,
    Root,
    ExpectIdentifier,
    ExpectBinaryFirst,
    ExpectBinary,
    ExpectDecimal,
    ExpectHexFirst,
    ExpectHex,
    ExpectPrefix,
    ExpectOperator2,
}

fn combine_operator(current: Operation, byte: u8) -> Option<Operation> {
    match (current, byte) {
        (Operation::And, b'&') => Some(Operation::LogicalAnd),
        (Operation::Or, b'|') => Some(Operation::LogicalOr),
        (Operation::Less, b'=') => Some(Operation::LessEqual),
        (Operation::Less, b'<') => Some(Operation::ShiftLeft),
        (Operation::Greater, b'=') => Some(Operation::GreaterEqual),
        (Operation::Greater, b'>') => Some(Operation::ShiftRight),
        (Operation::Assign, b'=') => Some(Operation::Equal),
        (Operation::Not, b'=') => Some(Operation::NotEqual),
        _ => None,
    }
}

fn lex_operator(tokens: &mut Vec<Token>, byte: u8, state: &mut LexState) {
    if *state == LexState::ExpectOperator2 {
        match tokens.last_mut() {
            Some(Token::Operator(current)) => {
                if let Some(combined) = combine_operator(*current, byte) {
                    *current = combined;
                    *state = LexState::Root;
                    return;
                }
            }
            Some(token) => {
                *token = Token::Error;
                *state = LexState::Error;
                return;
            }
            None => {
                *state = LexState::Error;
                return;
            }
        }
        // The C code falls through and appends the second operator, leaving the
        // state at `LEX_ERROR`.
        *state = LexState::Error;
    }
    let operation = match byte {
        b'=' => Operation::Assign,
        b'+' => Operation::Add,
        b'-' => Operation::Subtract,
        b'*' => Operation::Multiply,
        b'/' => Operation::Divide,
        b'%' => Operation::Modulo,
        b'&' => Operation::And,
        b'|' => Operation::Or,
        b'^' => Operation::Xor,
        b'<' => Operation::Less,
        b'>' => Operation::Greater,
        b'!' => Operation::Not,
        b'~' => Operation::Flip,
        _ => {
            *state = LexState::Error;
            return;
        }
    };
    tokens.push(Token::Operator(operation));
    *state = LexState::ExpectOperator2;
}

fn lex_value(tokens: &mut Vec<Token>, byte: u8, next: u32, state: &mut LexState) {
    match byte {
        b'=' | b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^' | b'<' | b'>' | b'!' => {
            tokens.push(Token::Uint(next));
            lex_operator(tokens, byte, state);
        }
        b')' => {
            tokens.push(Token::Uint(next));
            tokens.push(Token::CloseParen);
            *state = LexState::Root;
        }
        b' ' | b'\t' => {
            tokens.push(Token::Uint(next));
            *state = LexState::Root;
        }
        _ => *state = LexState::Error,
    }
}

fn eol_contains(eol: &[u8], byte: u8) -> bool {
    eol.contains(&byte)
}

/// Lexes an expression, returning the tokens and the number of bytes consumed.
///
/// The C original takes an explicit `eol` set and defaults it to `" \r\n"` when
/// the pointer is null. Passing an empty `eol` means only the input length and
/// NUL bytes terminate lexing, which is what the parser tests do.
#[must_use]
pub fn lex_expression(input: &[u8], eol: Option<&[u8]>) -> (Vec<Token>, usize) {
    let default_eol = b" \r\n";
    let eol = eol.unwrap_or(default_eol);
    let mut tokens = Vec::new();
    if input.is_empty() {
        return (tokens, 0);
    }

    let mut next = 0u32;
    let mut adjusted = 0usize;
    let mut state = LexState::Root;
    let mut token_start = 0usize;
    let mut position = 0usize;

    while position < input.len()
        && input[position] != 0
        && !eol_contains(eol, input[position])
        && state != LexState::Error
    {
        let byte = input[position];
        position += 1;
        adjusted += 1;

        let mut root = false;
        match state {
            LexState::ExpectOperator2 => {
                if matches!(byte, b'&' | b'|' | b'=' | b'<' | b'>') {
                    lex_operator(&mut tokens, byte, &mut state);
                    if state != LexState::ExpectOperator2 {
                        continue;
                    }
                }
                root = true;
            }
            LexState::Root => root = true,
            LexState::ExpectIdentifier => match byte {
                b'=' | b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^' | b'<' | b'>'
                | b'!' | b'~' => {
                    tokens.push(Token::Identifier(input[token_start..position - 1].to_vec()));
                    lex_operator(&mut tokens, byte, &mut state);
                }
                b')' => {
                    tokens.push(Token::Identifier(input[token_start..position - 1].to_vec()));
                    tokens.push(Token::CloseParen);
                    state = LexState::Root;
                }
                b' ' | b'\t' => {
                    tokens.push(Token::Identifier(input[token_start..position - 1].to_vec()));
                    state = LexState::Root;
                }
                _ => {}
            },
            LexState::ExpectBinaryFirst => {
                state = LexState::ExpectBinary;
                match byte {
                    b'0' | b'1' => {
                        next = next.wrapping_shl(1).wrapping_add(u32::from(byte - b'0'));
                    }
                    _ => lex_value(&mut tokens, byte, next, &mut state),
                }
            }
            LexState::ExpectBinary => match byte {
                b'0' | b'1' => {
                    next = next.wrapping_shl(1).wrapping_add(u32::from(byte - b'0'));
                }
                _ => lex_value(&mut tokens, byte, next, &mut state),
            },
            LexState::ExpectDecimal => match byte {
                b'0'..=b'9' => next = next.wrapping_mul(10).wrapping_add(u32::from(byte - b'0')),
                _ => lex_value(&mut tokens, byte, next, &mut state),
            },
            LexState::ExpectHexFirst => {
                state = LexState::ExpectHex;
                match byte {
                    b'0'..=b'9' => next = u32::from(byte - b'0'),
                    b'A'..=b'F' => next = u32::from(byte - b'A' + 10),
                    b'a'..=b'f' => next = u32::from(byte - b'a' + 10),
                    b':' => {
                        tokens.push(Token::Segment(next));
                        next = 0;
                    }
                    _ => lex_value(&mut tokens, byte, next, &mut state),
                }
            }
            LexState::ExpectHex => match byte {
                b'0'..=b'9' => next = next.wrapping_mul(16).wrapping_add(u32::from(byte - b'0')),
                b'A'..=b'F' => {
                    next = next
                        .wrapping_mul(16)
                        .wrapping_add(u32::from(byte - b'A' + 10));
                }
                b'a'..=b'f' => {
                    next = next
                        .wrapping_mul(16)
                        .wrapping_add(u32::from(byte - b'a' + 10));
                }
                b':' => {
                    tokens.push(Token::Segment(next));
                    next = 0;
                }
                _ => lex_value(&mut tokens, byte, next, &mut state),
            },
            LexState::ExpectPrefix => match byte {
                b'X' | b'x' => {
                    next = 0;
                    state = LexState::ExpectHexFirst;
                }
                b'B' | b'b' => {
                    next = 0;
                    state = LexState::ExpectBinaryFirst;
                }
                b'0'..=b'9' => {
                    next = u32::from(byte - b'0');
                    state = LexState::ExpectDecimal;
                }
                _ => lex_value(&mut tokens, byte, next, &mut state),
            },
            LexState::Error => {}
        }

        if root {
            token_start = position - 1;
            match byte {
                b'1'..=b'9' => {
                    state = LexState::ExpectDecimal;
                    next = u32::from(byte - b'0');
                }
                b'0' => {
                    state = LexState::ExpectPrefix;
                    next = 0;
                }
                b'$' => {
                    state = LexState::ExpectHexFirst;
                    next = 0;
                }
                b'(' => {
                    state = LexState::Root;
                    tokens.push(Token::OpenParen);
                }
                b'=' | b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^' | b'<' | b'>'
                | b'!' | b'~' => lex_operator(&mut tokens, byte, &mut state),
                b')' => tokens.push(Token::CloseParen),
                b' ' | b'\t' => {}
                _ => {
                    if byte.is_ascii_alphabetic() {
                        state = LexState::ExpectIdentifier;
                    } else {
                        state = LexState::Error;
                    }
                }
            }
        }
    }

    match state {
        LexState::ExpectBinary
        | LexState::ExpectDecimal
        | LexState::ExpectHex
        | LexState::ExpectPrefix => tokens.push(Token::Uint(next)),
        LexState::ExpectIdentifier => {
            tokens.push(Token::Identifier(input[token_start..position].to_vec()));
        }
        LexState::Root | LexState::ExpectOperator2 => {}
        _ => tokens.push(Token::Error),
    }

    (tokens, adjusted)
}

/// One node of a parsed expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseNode {
    /// The token held by the node.
    pub token: Token,
    /// Index of the parent node, if any.
    pub parent: Option<usize>,
    /// Index of the left child.
    pub lhs: Option<usize>,
    /// Index of the right child.
    pub rhs: Option<usize>,
    /// The precedence saved when the node was pushed.
    pub precedence: i32,
}

/// A parsed expression, stored as an index-based tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseTree {
    nodes: Vec<ParseNode>,
    root: usize,
}

impl ParseTree {
    /// Parses a token stream.
    ///
    /// Returns `None` when the C `parseLexedExpression` would return `false`.
    /// The token stream is modified in place to reflect unary operator
    /// conversion, matching the C original.
    pub fn parse(tokens: &mut [Token]) -> Option<Self> {
        let mut nodes = vec![ParseNode {
            token: Token::Error,
            parent: None,
            lhs: None,
            rhs: None,
            precedence: i32::MAX,
        }];
        let mut tree = 0usize;
        let mut precedence = i32::MAX;
        let mut open_parens = 0i32;
        let mut i = 0usize;

        while i < tokens.len() {
            let mut pop = false;
            let token = tokens[i].clone();
            match token {
                Token::Uint(_) | Token::Identifier(_) => {
                    if nodes[tree].token == Token::Error {
                        nodes[tree].token = token;
                    } else {
                        nodes[tree].token = Token::Error;
                        pop = true;
                    }
                    i += 1;
                }
                Token::Segment(value) => {
                    let lhs = nodes.len();
                    nodes.push(ParseNode {
                        token: Token::Uint(value),
                        parent: Some(tree),
                        lhs: None,
                        rhs: None,
                        precedence,
                    });
                    let rhs = nodes.len();
                    nodes.push(ParseNode {
                        token: Token::Error,
                        parent: Some(tree),
                        lhs: None,
                        rhs: None,
                        precedence,
                    });
                    nodes[tree].lhs = Some(lhs);
                    nodes[tree].rhs = Some(rhs);
                    nodes[tree].token = Token::Segment(value);
                    tree = rhs;
                    i += 1;
                }
                Token::OpenParen => {
                    open_parens += 1;
                    precedence = i32::MAX;
                    i += 1;
                }
                Token::CloseParen => {
                    if open_parens <= 0 {
                        nodes[tree].token = Token::Error;
                    }
                    open_parens -= 1;
                    i += 1;
                    pop = true;
                }
                Token::Operator(mut operation) => {
                    if nodes[tree].token == Token::Error {
                        match operation {
                            Operation::Subtract => operation = Operation::Negate,
                            Operation::Multiply => operation = Operation::Dereference,
                            _ => {}
                        }
                        tokens[i] = Token::Operator(operation);
                    }
                    let new_precedence = operation.precedence();
                    if new_precedence < precedence {
                        let new_tree = nodes.len();
                        nodes.push(nodes[tree].clone());
                        if let Some(lhs) = nodes[new_tree].lhs {
                            nodes[lhs].parent = Some(new_tree);
                        }
                        if let Some(rhs) = nodes[new_tree].rhs {
                            nodes[rhs].parent = Some(new_tree);
                        }
                        nodes[new_tree].parent = Some(tree);
                        nodes[tree].lhs = Some(new_tree);
                        let rhs = nodes.len();
                        nodes.push(ParseNode {
                            token: Token::Error,
                            parent: Some(tree),
                            lhs: None,
                            rhs: None,
                            precedence: new_precedence,
                        });
                        nodes[tree].rhs = Some(rhs);
                        nodes[tree].token = Token::Operator(operation);
                        precedence = new_precedence;
                        tree = rhs;
                        i += 1;
                    } else {
                        pop = true;
                    }
                }
                Token::Error => {
                    nodes[tree].token = Token::Error;
                    i += 1;
                    pop = true;
                }
            }

            if pop {
                if nodes[tree].token == Token::Error
                    && let Some(parent) = nodes[tree].parent
                {
                    nodes[parent].token = Token::Error;
                }
                match nodes[tree].parent {
                    Some(parent) => {
                        tree = parent;
                        precedence = nodes[tree].precedence;
                    }
                    None => break,
                }
            }
        }

        if open_parens != 0 || nodes[0].token == Token::Error {
            None
        } else {
            Some(Self { nodes, root: 0 })
        }
    }

    /// Index of the root node (always zero in the current implementation).
    #[must_use]
    pub fn root(&self) -> usize {
        self.root
    }

    /// All nodes in creation order.
    #[must_use]
    pub fn nodes(&self) -> &[ParseNode] {
        &self.nodes
    }

    /// A node by index.
    #[must_use]
    pub fn node(&self, index: usize) -> Option<&ParseNode> {
        self.nodes.get(index)
    }

    /// Evaluates the tree. Returns `(value, segment)` on success.
    ///
    /// The segment is `-1` when the result is not a raw segment address.
    ///
    /// This follows the C iterative evaluator rather than a simple recursive
    /// walk. In particular, the C code keeps unwinding after an operation
    /// fails, so a later (outer) operation can overwrite `ok`; `1 || 1/0`
    /// therefore succeeds with value `1`. That behavior is preserved.
    pub fn evaluate(&self, environment: &dyn Environment) -> Result<(i32, i32), EvalError> {
        let mut stack: Vec<i32> = Vec::new();
        let mut tree = Some(self.root);
        let mut next_branch: i32;
        let mut ok = true;
        let mut error = None;
        let mut tmp_value = 0i32;
        let mut tmp_segment = -1i32;

        while ok {
            let Some(index) = tree else {
                break;
            };
            let node = self.nodes.get(index).ok_or(EvalError::InvalidTree)?;
            match &node.token {
                Token::Uint(value) => {
                    next_branch = 2;
                    tmp_segment = -1;
                    tmp_value = *value as i32;
                }
                Token::Segment(_) => next_branch = 0,
                Token::Operator(operation) => {
                    if operation.is_unary() {
                        next_branch = 1;
                    } else {
                        next_branch = 0;
                    }
                }
                Token::Identifier(name) => {
                    match environment.lookup_identifier(name) {
                        Some((value, segment)) => {
                            tmp_value = value;
                            tmp_segment = segment;
                        }
                        None => {
                            ok = false;
                            error = Some(EvalError::UnknownIdentifier);
                            break;
                        }
                    }
                    next_branch = 2;
                }
                Token::Error | Token::OpenParen | Token::CloseParen => {
                    ok = false;
                    error = Some(EvalError::InvalidTree);
                    break;
                }
            }

            let mut got_tree = false;
            while !got_tree {
                let Some(current) = tree else {
                    break;
                };
                match next_branch {
                    0 => {
                        stack.push(tmp_value);
                        stack.push(tmp_segment);
                        stack.push(0);
                        tree = self.nodes[current].lhs;
                        got_tree = true;
                    }
                    1 => {
                        stack.push(tmp_value);
                        stack.push(tmp_segment);
                        stack.push(1);
                        tree = self.nodes[current].rhs;
                        got_tree = true;
                    }
                    _ => {
                        if stack.is_empty() {
                            tree = None;
                            break;
                        }
                        next_branch = stack.pop().unwrap_or(2);
                        tree = self.nodes[current].parent;
                        if next_branch == 0 {
                            next_branch += 1;
                        } else if let Some(parent) = tree {
                            next_branch = 2;
                            match &self.nodes[parent].token {
                                Token::Operator(operation) => {
                                    let rhs = tmp_value;
                                    let (lhs, lhs_segment) = if stack.len() >= 2 {
                                        (stack[stack.len() - 2], stack[stack.len() - 1])
                                    } else {
                                        (0, -1)
                                    };
                                    tmp_segment = lhs_segment;
                                    let (success, result_error) = perform_operation(
                                        *operation,
                                        lhs,
                                        rhs,
                                        &mut tmp_value,
                                        &mut tmp_segment,
                                        environment,
                                    );
                                    ok = success;
                                    if !success {
                                        error = Some(result_error);
                                    }
                                }
                                Token::Segment(_) if stack.len() >= 2 => {
                                    tmp_segment = stack[stack.len() - 2];
                                }
                                _ => {}
                            }
                        }
                        let keep = stack.len().saturating_sub(2);
                        stack.truncate(keep);
                    }
                }
            }
            if tree.is_none() {
                break;
            }
        }

        if ok {
            Ok((tmp_value, tmp_segment))
        } else {
            Err(error.unwrap_or(EvalError::InvalidTree))
        }
    }
}

fn perform_operation(
    operation: Operation,
    current: i32,
    next: i32,
    value: &mut i32,
    segment: &mut i32,
    environment: &dyn Environment,
) -> (bool, EvalError) {
    let result = match operation {
        Operation::Assign => next,
        Operation::Add => current.wrapping_add(next),
        Operation::Subtract => current.wrapping_sub(next),
        Operation::Multiply => current.wrapping_mul(next),
        Operation::Divide => {
            if next == 0 {
                return (false, EvalError::DivideByZero);
            }
            current.wrapping_div(next)
        }
        Operation::Modulo => {
            if next == 0 {
                return (false, EvalError::ModuloByZero);
            }
            current.wrapping_rem(next)
        }
        Operation::And => current & next,
        Operation::Or => current | next,
        Operation::Xor => current ^ next,
        Operation::Less => i32::from(current < next),
        Operation::Greater => i32::from(current > next),
        Operation::Equal => i32::from(current == next),
        Operation::NotEqual => i32::from(current != next),
        Operation::LogicalAnd => i32::from(current != 0 && next != 0),
        Operation::LogicalOr => i32::from(current != 0 || next != 0),
        Operation::LessEqual => i32::from(current <= next),
        Operation::GreaterEqual => i32::from(current >= next),
        Operation::Negate => next.wrapping_neg(),
        Operation::Flip => !next,
        Operation::Not => i32::from(next == 0),
        Operation::ShiftLeft => current.wrapping_shl(next as u32),
        Operation::ShiftRight => current.wrapping_shr(next as u32),
        Operation::Dereference => {
            let read = if *segment < 0 {
                environment.bus_read8(next as u32)
            } else {
                environment.raw_read8(next as u32, *segment)
            };
            *segment = -1;
            *value = read as i32;
            return (true, EvalError::InvalidTree);
        }
    };
    *value = result;
    (true, EvalError::InvalidTree)
}

/// The register/memory view used while evaluating an expression.
pub trait Environment {
    /// Looks up an identifier, returning `(value, segment)`. `None` mirrors a
    /// failed `mDebuggerLookupIdentifier`.
    fn lookup_identifier(&self, name: &[u8]) -> Option<(i32, i32)>;

    /// C `core->busRead8`.
    fn bus_read8(&self, address: u32) -> u32;

    /// C `core->rawRead8`.
    fn raw_read8(&self, address: u32, segment: i32) -> u32;
}

/// Why an expression could not be evaluated. The C original only reports
/// success/failure; these variants identify the same failure points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvalError {
    /// The tree contains an error or is missing an operand.
    InvalidTree,
    /// An identifier did not resolve.
    UnknownIdentifier,
    /// Division by zero.
    DivideByZero,
    /// Modulo by zero.
    ModuloByZero,
}
