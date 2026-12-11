//! Differential tests for the expression parser and evaluator against
//! `src/debugger/parser.c`.

use std::ffi::{CString, c_void};

use debugger_tools::parser::{Environment, ParseTree, Token, lex_expression};

unsafe extern "C" {
    fn oracle_parser_new() -> *mut c_void;
    fn oracle_parser_free(handle: *mut c_void);
    fn oracle_parser_add_identifier(handle: *mut c_void, name: *const i8, value: i32, segment: i32);
    fn oracle_parser_clear_identifiers(handle: *mut c_void);
    fn oracle_lex(
        string: *const i8,
        length: i32,
        empty_eol: i32,
        out_types: *mut i32,
        out_values: *mut u32,
        idents: *mut i8,
        ident_stride: usize,
        max_tokens: i32,
        adjusted: *mut i32,
    ) -> i32;
    fn oracle_parse_eval(
        handle: *mut c_void,
        string: *const i8,
        length: i32,
        empty_eol: i32,
        parsed: *mut i32,
        value: *mut i32,
        segment: *mut i32,
    ) -> i32;
    fn oracle_tree_dump(
        string: *const i8,
        length: i32,
        empty_eol: i32,
        out_types: *mut i32,
        out_values: *mut u32,
        idents: *mut i8,
        ident_stride: usize,
        max_nodes: i32,
    ) -> i32;
}

const TOKEN_ERROR: i32 = 0;
const TOKEN_UINT: i32 = 1;
const TOKEN_IDENTIFIER: i32 = 2;
const TOKEN_OPERATOR: i32 = 3;
const TOKEN_OPEN_PAREN: i32 = 4;
const TOKEN_CLOSE_PAREN: i32 = 5;
const TOKEN_SEGMENT: i32 = 6;

const IDENT_STRIDE: usize = 64;
const MAX_TOKENS: usize = 256;

#[derive(Debug, PartialEq, Eq)]
struct LexedToken {
    kind: i32,
    value: u32,
    ident: Vec<u8>,
}

fn c_lex(expression: &str, empty_eol: bool) -> (Vec<LexedToken>, usize) {
    let string = CString::new(expression).expect("no NUL in generated expressions");
    let mut types = vec![0i32; MAX_TOKENS];
    let mut values = vec![0u32; MAX_TOKENS];
    let mut idents = vec![0i8; MAX_TOKENS * IDENT_STRIDE];
    let mut adjusted = 0i32;
    let count = unsafe {
        oracle_lex(
            string.as_ptr(),
            expression.len() as i32,
            i32::from(empty_eol),
            types.as_mut_ptr(),
            values.as_mut_ptr(),
            idents.as_mut_ptr(),
            IDENT_STRIDE,
            MAX_TOKENS as i32,
            &mut adjusted,
        )
    } as usize;
    assert!(
        count <= MAX_TOKENS,
        "token buffer too small for {expression:?}"
    );
    let tokens = (0..count)
        .map(|index| {
            let mut ident = Vec::new();
            if types[index] == TOKEN_IDENTIFIER {
                let start = index * IDENT_STRIDE;
                let bytes = &idents[start..start + IDENT_STRIDE];
                let end = bytes
                    .iter()
                    .position(|&byte| byte == 0)
                    .unwrap_or(IDENT_STRIDE);
                ident.extend(bytes[..end].iter().map(|&byte| byte as u8));
            }
            LexedToken {
                kind: types[index],
                value: values[index],
                ident,
            }
        })
        .collect();
    (tokens, adjusted as usize)
}

fn c_tree(expression: &str) -> Option<Vec<LexedToken>> {
    let string = CString::new(expression).expect("no NUL in generated expressions");
    let mut types = vec![0i32; MAX_TOKENS];
    let mut values = vec![0u32; MAX_TOKENS];
    let mut idents = vec![0i8; MAX_TOKENS * IDENT_STRIDE];
    let count = unsafe {
        oracle_tree_dump(
            string.as_ptr(),
            expression.len() as i32,
            1,
            types.as_mut_ptr(),
            values.as_mut_ptr(),
            idents.as_mut_ptr(),
            IDENT_STRIDE,
            MAX_TOKENS as i32,
        )
    };
    if count < 0 {
        return None;
    }
    let mut tokens = Vec::new();
    for index in 0..count as usize {
        let mut ident = Vec::new();
        if types[index] == TOKEN_IDENTIFIER {
            let start = index * IDENT_STRIDE;
            let bytes = &idents[start..start + IDENT_STRIDE];
            let end = bytes
                .iter()
                .position(|&byte| byte == 0)
                .unwrap_or(IDENT_STRIDE);
            ident.extend(bytes[..end].iter().map(|&byte| byte as u8));
        }
        tokens.push(LexedToken {
            kind: types[index],
            value: values[index],
            ident,
        });
    }
    Some(tokens)
}

fn rust_tree_token(token: &Token) -> LexedToken {
    match token {
        Token::Error => LexedToken {
            kind: TOKEN_ERROR,
            value: 0,
            ident: Vec::new(),
        },
        Token::Uint(value) => LexedToken {
            kind: TOKEN_UINT,
            value: *value,
            ident: Vec::new(),
        },
        Token::Identifier(name) => LexedToken {
            kind: TOKEN_IDENTIFIER,
            value: 0,
            ident: name.clone(),
        },
        Token::Operator(operation) => LexedToken {
            kind: TOKEN_OPERATOR,
            value: *operation as i32 as u32,
            ident: Vec::new(),
        },
        Token::OpenParen => LexedToken {
            kind: TOKEN_OPEN_PAREN,
            value: 0,
            ident: Vec::new(),
        },
        Token::CloseParen => LexedToken {
            kind: TOKEN_CLOSE_PAREN,
            value: 0,
            ident: Vec::new(),
        },
        Token::Segment(_) => LexedToken {
            // The C tree stores only the segment node's type; the value lives
            // in the left child.
            kind: TOKEN_SEGMENT,
            value: 0,
            ident: Vec::new(),
        },
    }
}

fn rust_tree(expression: &str) -> Option<Vec<LexedToken>> {
    let (mut tokens, _) = lex_expression(expression.as_bytes(), Some(b""));
    let tree = ParseTree::parse(&mut tokens)?;
    let mut out = Vec::new();
    let mut stack = vec![tree.root()];
    while let Some(index) = stack.pop() {
        let node = tree.node(index).expect("valid node");
        out.push(rust_tree_token(&node.token));
        if let Some(rhs) = node.rhs {
            stack.push(rhs);
        }
        if let Some(lhs) = node.lhs {
            stack.push(lhs);
        }
    }
    Some(out)
}

fn check_tree(expression: &str) {
    let c_tree = c_tree(expression);
    let rust_tree = rust_tree(expression);
    assert_eq!(
        rust_tree.is_some(),
        c_tree.is_some(),
        "parse success mismatch for {expression:?}"
    );
    if let (Some(rust_tree), Some(c_tree)) = (rust_tree, c_tree) {
        assert_eq!(rust_tree, c_tree, "tree mismatch for {expression:?}");
    }
}

fn rust_lex(expression: &str, empty_eol: bool) -> (Vec<LexedToken>, usize) {
    let eol = if empty_eol { Some(&b""[..]) } else { None };
    let (tokens, adjusted) = lex_expression(expression.as_bytes(), eol);
    let tokens = tokens
        .into_iter()
        .map(|token| match token {
            Token::Error => LexedToken {
                kind: TOKEN_ERROR,
                value: 0,
                ident: Vec::new(),
            },
            Token::Uint(value) => LexedToken {
                kind: TOKEN_UINT,
                value,
                ident: Vec::new(),
            },
            Token::Identifier(name) => LexedToken {
                kind: TOKEN_IDENTIFIER,
                value: 0,
                ident: name,
            },
            Token::Operator(operation) => LexedToken {
                kind: TOKEN_OPERATOR,
                value: operation as i32 as u32,
                ident: Vec::new(),
            },
            Token::OpenParen => LexedToken {
                kind: TOKEN_OPEN_PAREN,
                value: 0,
                ident: Vec::new(),
            },
            Token::CloseParen => LexedToken {
                kind: TOKEN_CLOSE_PAREN,
                value: 0,
                ident: Vec::new(),
            },
            Token::Segment(value) => LexedToken {
                kind: TOKEN_SEGMENT,
                value,
                ident: Vec::new(),
            },
        })
        .collect();
    (tokens, adjusted)
}

struct TestEnvironment {
    identifiers: Vec<(Vec<u8>, i32, i32)>,
}

impl TestEnvironment {
    fn new() -> Self {
        Self {
            identifiers: vec![
                (b"a".to_vec(), 3, -1),
                (b"b".to_vec(), 0x1234, -1),
                (b"foo".to_vec(), -7, -1),
                (b"x".to_vec(), 2, 1),
                (b"y".to_vec(), 0x10, 2),
                (b"r0".to_vec(), 0x8000, -1),
            ],
        }
    }
}

fn oracle_read(address: u32, segment: i32, bus: bool) -> u32 {
    address
        .wrapping_mul(7)
        .wrapping_add((segment.wrapping_add(1) as u32).wrapping_mul(13))
        .wrapping_add(if bus { 0x5A } else { 0xA5 })
        .wrapping_add(address >> 8)
        & 0xFF
}

impl Environment for TestEnvironment {
    fn lookup_identifier(&self, name: &[u8]) -> Option<(i32, i32)> {
        self.identifiers
            .iter()
            .find(|(identifier, _, _)| identifier.as_slice() == name)
            .map(|(_, value, segment)| (*value, *segment))
    }

    fn bus_read8(&self, address: u32) -> u32 {
        oracle_read(address, -1, true)
    }

    fn raw_read8(&self, address: u32, segment: i32) -> u32 {
        oracle_read(address, segment, false)
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u32
    }

    fn range(&mut self, max: usize) -> usize {
        if max == 0 {
            0
        } else {
            self.next() as usize % max
        }
    }
}

fn random_soup(rng: &mut Rng) -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefxXbB$:+-*/%&|^<>!=()~ a";
    let length = rng.range(25);
    let mut expression = String::with_capacity(length);
    for _ in 0..length {
        expression.push(char::from(ALPHABET[rng.range(ALPHABET.len())]));
    }
    expression
}

fn random_atom(rng: &mut Rng) -> String {
    match rng.range(10) {
        0 | 1 => rng.range(1000).to_string(),
        2 => format!("0x{:X}", rng.range(0x10000)),
        3 => format!("0b{:b}", rng.range(256)),
        4 => format!("${:X}", rng.range(0x100)),
        5..=7 => ["a", "b", "foo", "x", "y", "r0"][rng.range(6)].to_owned(),
        8 => format!("({})", random_expression(rng, 2)),
        _ => rng.range(2).to_string(),
    }
}

fn random_expression(rng: &mut Rng, depth: usize) -> String {
    if depth == 0 || rng.range(4) == 0 {
        return random_atom(rng);
    }
    match rng.range(10) {
        0 => format!("-{}", random_expression(rng, depth - 1)),
        1 => format!("!{}", random_expression(rng, depth - 1)),
        2 => format!("*{}", random_expression(rng, depth - 1)),
        3 => format!("({})", random_expression(rng, depth - 1)),
        4 => format!("${:X}:{}", rng.range(4), random_expression(rng, depth - 1)),
        _ => {
            const OPERATORS: &[&str] = &[
                "+", "-", "*", "/", "%", "&", "|", "^", "<", ">", "==", "!=", "&&", "||", "<=",
                ">=", "<<", ">>", "=",
            ];
            let op = OPERATORS[rng.range(OPERATORS.len())];
            format!(
                "{} {} {}",
                random_expression(rng, depth - 1),
                op,
                random_expression(rng, depth - 1)
            )
        }
    }
}

fn check_lex(expression: &str, empty_eol: bool) {
    let (c_tokens, c_adjusted) = c_lex(expression, empty_eol);
    let (rust_tokens, rust_adjusted) = rust_lex(expression, empty_eol);
    assert_eq!(
        rust_tokens, c_tokens,
        "token mismatch for {expression:?} (empty_eol={empty_eol})"
    );
    assert_eq!(
        rust_adjusted, c_adjusted,
        "adjusted mismatch for {expression:?} (empty_eol={empty_eol})"
    );
}

unsafe fn check_eval(handle: *mut c_void, environment: &TestEnvironment, expression: &str) {
    let string = CString::new(expression).expect("no NUL in generated expressions");
    let mut c_parsed = 0i32;
    let mut c_value = 0i32;
    let mut c_segment = 0i32;
    let c_ok = unsafe {
        oracle_parse_eval(
            handle,
            string.as_ptr(),
            expression.len() as i32,
            1,
            &mut c_parsed,
            &mut c_value,
            &mut c_segment,
        )
    } != 0;

    let (mut tokens, _) = lex_expression(expression.as_bytes(), Some(b""));
    let tree = ParseTree::parse(&mut tokens);
    assert_eq!(
        tree.is_some(),
        c_parsed != 0,
        "parse success mismatch for {expression:?}"
    );
    let rust_eval = tree
        .as_ref()
        .and_then(|tree| tree.evaluate(environment).ok());
    assert_eq!(
        rust_eval.is_some(),
        c_ok,
        "evaluation success mismatch for {expression:?}"
    );
    if let (Some((value, segment)), true) = (rust_eval, c_ok) {
        assert_eq!(value, c_value, "value mismatch for {expression:?}");
        assert_eq!(segment, c_segment, "segment mismatch for {expression:?}");
    }
}

#[test]
fn lexer_matches_c_on_fixed_cases() {
    let cases = [
        "", "0", "1", "10", "0b10", "0B101", "0x10", "0XFF", "$10", "$10:20", "1a", "a", "abc",
        "a+b", "1+2", "(1+2)*3", "+", "1 2", "1 2 3", "$1:2+3", "1<<2", "1<2", "1<=2", "1&&2",
        "1&&&2", "1==2", "1=2", "1!=2", "1~2", "~1", "1+", "-1", "*1", "!0", "1/0", "1%0", "0x",
        "0b", "$", "$:", "0x:1", "1,", "1@", "1?", "1\r\n2", "a b", "(1", "1)", "((1))", "1+2*3",
        "1*2+3", "a=1", "1:2", "0x1:", "0b1:", "$1:$2:3", "0b102", "0xG", "8/2", "8%3", "1&&2||3",
        "1&2|3^4", "1<<2>>1", "(1+2", "1+2)", "a+b*c", "a*b+c", "-a*b", "!-1", "**1",
    ];
    for case in cases {
        check_lex(case, true);
        check_lex(case, false);
    }
}

#[test]
fn lexer_matches_c_on_random_soup() {
    let mut rng = Rng(0x1234_5678_9ABC_DEF0);
    for _ in 0..4000 {
        let expression = random_soup(&mut rng);
        check_lex(&expression, true);
    }
    for _ in 0..1000 {
        let expression = random_soup(&mut rng);
        check_lex(&expression, false);
    }
}

#[test]
fn tree_shape_matches_c() {
    for case in [
        "1+2*3",
        "(1+2)*3",
        "1*2+3",
        "1+2<<1",
        "1<<2+1",
        "a=b+c*d",
        "$1:2+3",
        "$1:b * !r0 == 5",
        "1 || 1/0",
        "!x > b / ($1:b * !r0) == 0xE413",
        "-(1)^2",
        "*1+2",
        "1+*2",
        "1++2",
    ] {
        check_tree(case);
    }

    let mut rng = Rng(0xCAFE_F00D_1234_5678);
    for _ in 0..2000 {
        check_tree(&random_soup(&mut rng));
    }
    for _ in 0..1000 {
        check_tree(&random_expression(&mut rng, 4));
    }
}

#[test]
fn evaluation_matches_c() {
    unsafe {
        let handle = oracle_parser_new();
        let environment = TestEnvironment::new();
        for (name, value, segment) in &environment.identifiers {
            let name = CString::new(name.as_slice()).unwrap();
            oracle_parser_add_identifier(handle, name.as_ptr(), *value, *segment);
        }

        let mut rng = Rng(0x0BAD_F00D_DEAD_BEEF);
        for _ in 0..1500 {
            let expression = random_expression(&mut rng, 4);
            check_eval(handle, &environment, &expression);
            check_lex(&expression, true);
        }
        for _ in 0..1500 {
            let expression = random_soup(&mut rng);
            check_eval(handle, &environment, &expression);
        }

        oracle_parser_clear_identifiers(handle);
        oracle_parser_free(handle);
    }
}

#[test]
fn evaluation_handles_errors_and_precedence() {
    unsafe {
        let handle = oracle_parser_new();
        let mut environment = TestEnvironment::new();
        for (name, value, segment) in &environment.identifiers {
            let name = CString::new(name.as_slice()).unwrap();
            oracle_parser_add_identifier(handle, name.as_ptr(), *value, *segment);
        }
        // Add an identifier whose value only makes the division error reachable.
        environment.identifiers.push((b"zero".to_vec(), 0, -1));
        let name = CString::new("zero").unwrap();
        oracle_parser_add_identifier(handle, name.as_ptr(), 0, -1);

        for expression in [
            "1+2*3", "(1+2)*3", "1<<2+1", "1+2<<1", "a=2", "a=b", "1/zero", "1%zero", "unknown",
            "*a", "x:*y", "$1:*y", "-a", "~1", "!a", "1&&2||0", "5>4", "5>=5", "5<=4", "5==5",
            "5!=5",
        ] {
            check_eval(handle, &environment, expression);
        }

        oracle_parser_clear_identifiers(handle);
        oracle_parser_free(handle);
    }
}
