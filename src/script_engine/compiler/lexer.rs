//! Lightweight lexical scanner and syntax-shape helpers for the TypeScript v2 compiler.

/// Classifies parentheses relevant to TypeScript type stripping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ParenKind {
    /// Parameter list of a function or arrow function.
    FnParams,
    /// Ordinary grouping or call parenthesis.
    Expr,
}

/// Boundary mode when skipping a TypeScript type expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TypeStop {
    /// Stop before `,`, `)`, `=` (at depth 0).
    Param,
    /// Stop before `=>` or `{` (at depth 0).
    ReturnType,
    /// Stop before `=` or `;` or newline (at depth 0).
    VarDecl,
    /// Stop before delimiter/operator after `as <Type>`.
    AsExpr,
}

/// Lexer token category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TokKind {
    /// Identifier or keyword.
    Ident,
    /// Numeric literal.
    Number,
    /// Single or multi-char punctuation / operator.
    Punct,
    /// Single/double-quoted string literal.
    String,
    /// Template literal `` `...` ``.
    Template,
    /// Whitespace or newline.
    Whitespace,
    /// `//` or `/* ... */` comment.
    Comment,
}

/// Single token produced by the lightweight JS/TS lexer.
#[derive(Debug, Clone)]
pub(super) struct Token {
    /// Category.
    pub(super) kind: TokKind,
    /// Raw source slice.
    pub(super) text: String,
}

/// Tokenizes JS/TS source while keeping strings, template literals, and comments intact.
pub(super) fn tokenize(input: &str) -> Vec<Token> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut tokens = Vec::new();
    let mut i = 0usize;

    while i < len {
        let ch = bytes[i];
        if ch.is_ascii_whitespace() {
            let start = i;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            tokens.push(Token {
                kind: TokKind::Whitespace,
                text: input[start..i].to_string(),
            });
        } else if ch == b'/' && i + 1 < len && (bytes[i + 1] == b'/' || bytes[i + 1] == b'*') {
            let (end, tok) = scan_comment_token(input, i);
            i = end;
            tokens.push(tok);
        } else if ch == b'\'' || ch == b'"' {
            let (end, tok) = scan_quoted_string(input, i, ch);
            i = end;
            tokens.push(tok);
        } else if ch == b'`' {
            let (end, tok) = scan_template_literal(input, i);
            i = end;
            tokens.push(tok);
        } else if ch.is_ascii_alphabetic() || ch == b'_' || ch == b'$' || ch >= 0x80 {
            let start = i;
            while i < len {
                let c = input[i..].chars().next().unwrap_or('\0');
                if c.is_alphanumeric() || c == '_' || c == '$' {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            tokens.push(Token {
                kind: TokKind::Ident,
                text: input[start..i].to_string(),
            });
        } else if ch.is_ascii_digit() {
            let start = i;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
            {
                i += 1;
            }
            tokens.push(Token {
                kind: TokKind::Number,
                text: input[start..i].to_string(),
            });
        } else {
            let (end, tok) = scan_punct_token(input, i);
            i = end;
            tokens.push(tok);
        }
    }

    tokens
}

/// Scans a `//` line comment or `/* ... */` block comment starting at `start`.
fn scan_comment_token(input: &str, start: usize) -> (usize, Token) {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = start + 2;
    if bytes[start + 1] == b'/' {
        while i < len && bytes[i] != b'\n' {
            i += 1;
        }
    } else {
        while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
            i += 1;
        }
        i = (i + 2).min(len);
    }
    (
        i,
        Token {
            kind: TokKind::Comment,
            text: input[start..i].to_string(),
        },
    )
}

/// Scans a single or double-quoted string literal starting at `start`.
fn scan_quoted_string(input: &str, start: usize, quote: u8) -> (usize, Token) {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = start + 1;
    while i < len {
        if bytes[i] == b'\\' && i + 1 < len {
            i += 2;
            continue;
        }
        if bytes[i] == quote {
            i += 1;
            break;
        }
        i += 1;
    }
    (
        i,
        Token {
            kind: TokKind::String,
            text: input[start..i].to_string(),
        },
    )
}

/// Scans a template literal `` `...${...}...` `` starting at `start`.
fn scan_template_literal(input: &str, start: usize) -> (usize, Token) {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = start + 1;
    let mut interp_depth = 0usize;
    while i < len {
        if bytes[i] == b'\\' && i + 1 < len {
            i += 2;
            continue;
        }
        if bytes[i] == b'$' && i + 1 < len && bytes[i + 1] == b'{' {
            interp_depth += 1;
            i += 2;
            continue;
        }
        if interp_depth > 0 {
            if bytes[i] == b'{' {
                interp_depth += 1;
            } else if bytes[i] == b'}' {
                interp_depth -= 1;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'`' {
            i += 1;
            break;
        }
        i += 1;
    }
    (
        i,
        Token {
            kind: TokKind::Template,
            text: input[start..i].to_string(),
        },
    )
}

/// Scans multi-character or single-character punctuation at `start`.
fn scan_punct_token(input: &str, start: usize) -> (usize, Token) {
    let rest = &input[start..];
    let multi = [
        "===", "!==", "??=", "=>", "?.", "??", "&&", "||", "==", "!=",
    ]
    .into_iter()
    .find(|op| rest.starts_with(op));
    if let Some(op) = multi {
        return (
            start + op.len(),
            Token {
                kind: TokKind::Punct,
                text: op.to_string(),
            },
        );
    }
    let ch_char = rest.chars().next().unwrap_or(' ');
    (
        start + ch_char.len_utf8(),
        Token {
            kind: TokKind::Punct,
            text: ch_char.to_string(),
        },
    )
}

/// Returns the index of the next non-whitespace/non-comment token after `idx`.
pub(super) fn next_non_ws_idx(tokens: &[Token], mut idx: usize) -> Option<usize> {
    idx += 1;
    while idx < tokens.len() {
        if !matches!(tokens[idx].kind, TokKind::Whitespace | TokKind::Comment) {
            return Some(idx);
        }
        idx += 1;
    }
    None
}

/// Returns the text of the next non-whitespace/non-comment token after `idx`.
pub(super) fn next_non_ws_text(tokens: &[Token], idx: usize) -> Option<&str> {
    next_non_ws_idx(tokens, idx).map(|i| tokens[i].text.as_str())
}

/// Returns true if the next non-whitespace token is an identifier.
pub(super) fn next_non_ws_is_ident(tokens: &[Token], idx: usize) -> bool {
    next_non_ws_idx(tokens, idx).is_some_and(|i| tokens[i].kind == TokKind::Ident)
}

/// Returns the index of the previous non-whitespace/non-comment token before `idx`.
pub(super) fn prev_non_ws_idx(tokens: &[Token], idx: usize) -> Option<usize> {
    let mut cur = idx;
    while cur > 0 {
        cur -= 1;
        if !matches!(tokens[cur].kind, TokKind::Whitespace | TokKind::Comment) {
            return Some(cur);
        }
    }
    None
}

/// Checks whether token `idx` starts a statement (preceded by start, `;`, `{`, `}`, or newline).
pub(super) fn is_stmt_start(tokens: &[Token], idx: usize) -> bool {
    let Some(prev) = prev_non_ws_idx(tokens, idx) else {
        return true;
    };
    if matches!(tokens[prev].text.as_str(), ";" | "{" | "}") {
        return true;
    }
    tokens[prev + 1..idx]
        .iter()
        .any(|t| t.kind == TokKind::Whitespace && t.text.contains('\n'))
}

/// Skips an `interface Foo { ... }` declaration.
pub(super) fn skip_interface_decl(tokens: &[Token], mut idx: usize) -> usize {
    let mut depth = 0usize;
    let mut seen_brace = false;
    while idx < tokens.len() {
        if tokens[idx].text == "{" {
            depth += 1;
            seen_brace = true;
        } else if tokens[idx].text == "}" {
            depth = depth.saturating_sub(1);
            if seen_brace && depth == 0 {
                return idx + 1;
            }
        }
        idx += 1;
    }
    idx
}

/// Skips a `type Foo = ...;` declaration.
pub(super) fn skip_type_alias(tokens: &[Token], mut idx: usize) -> usize {
    let mut depth = 0usize;
    while idx < tokens.len() {
        match tokens[idx].text.as_str() {
            "{" | "(" | "[" | "<" => depth += 1,
            "}" | ")" | "]" | ">" => depth = depth.saturating_sub(1),
            ";" if depth == 0 => return idx + 1,
            _ => {}
        }
        idx += 1;
    }
    idx
}

/// Skips an `import type ...` statement until `;` or newline.
pub(super) fn skip_until_semi_or_newline(tokens: &[Token], mut idx: usize) -> usize {
    while idx < tokens.len() {
        if tokens[idx].text == ";" {
            return idx + 1;
        }
        if tokens[idx].kind == TokKind::Whitespace && tokens[idx].text.contains('\n') {
            return idx + 1;
        }
        idx += 1;
    }
    idx
}

/// Checks whether `(` at `idx` opens a function/arrow parameter list.
pub(super) fn is_fn_param_open(tokens: &[Token], idx: usize) -> bool {
    if let Some(prev) = prev_non_ws_idx(tokens, idx) {
        if tokens[prev].text == "function" {
            return true;
        }
        if tokens[prev].kind == TokKind::Ident
            && let Some(prev2) = prev_non_ws_idx(tokens, prev)
            && tokens[prev2].text == "function"
        {
            return true;
        }
    }
    looks_like_arrow_params(tokens, idx)
}

/// Scans forward from `(` to check if the matching `)` is followed by `=>` or `: <Type> =>`.
pub(super) fn looks_like_arrow_params(tokens: &[Token], open_idx: usize) -> bool {
    let mut depth = 0usize;
    let mut i = open_idx;
    while i < tokens.len() {
        if tokens[i].text == "(" {
            depth += 1;
        } else if tokens[i].text == ")" {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return looks_like_arrow_return(tokens, i + 1);
            }
        }
        i += 1;
    }
    false
}

/// Returns true if tokens starting at `after_paren` match `=>` or `: <Type> =>`.
pub(super) fn looks_like_arrow_return(tokens: &[Token], after_paren: usize) -> bool {
    let Some(first) = next_non_ws_idx(tokens, after_paren.saturating_sub(1)) else {
        return false;
    };
    if tokens[first].text == "=>" {
        return true;
    }
    if tokens[first].text == ":" {
        let stop_idx = skip_type_expr(tokens, first + 1, TypeStop::ReturnType);
        return stop_idx < tokens.len() && tokens[stop_idx].text == "=>";
    }
    false
}

/// Checks if `:` at `colon_idx` belongs to a `const/let/var ident: Type` declaration.
pub(super) fn is_var_type_annotation(tokens: &[Token], colon_idx: usize) -> bool {
    let Some(ident_idx) = prev_non_ws_idx(tokens, colon_idx) else {
        return false;
    };
    if tokens[ident_idx].kind != TokKind::Ident {
        return false;
    }
    let Some(kw_idx) = prev_non_ws_idx(tokens, ident_idx) else {
        return false;
    };
    matches!(tokens[kw_idx].text.as_str(), "const" | "let" | "var")
}

/// Checks if `as`/`satisfies` at `idx` is a TypeScript assertion.
pub(super) fn is_as_assertion_context(tokens: &[Token], idx: usize) -> bool {
    let Some(prev) = prev_non_ws_idx(tokens, idx) else {
        return false;
    };
    if !(tokens[prev].kind == TokKind::Ident
        || tokens[prev].kind == TokKind::Number
        || tokens[prev].kind == TokKind::String
        || tokens[prev].kind == TokKind::Template
        || matches!(tokens[prev].text.as_str(), ")" | "]" | "}"))
    {
        return false;
    }
    if tokens[prev].text == "*" {
        return false;
    }
    if let Some(prev2) = prev_non_ws_idx(tokens, prev)
        && matches!(tokens[prev2].text.as_str(), "{" | ",")
    {
        let mut scan = prev2;
        while scan > 0 {
            if tokens[scan].text == "import" {
                return false;
            }
            if matches!(tokens[scan].text.as_str(), ";" | "}") {
                break;
            }
            scan -= 1;
        }
    }
    next_non_ws_idx(tokens, idx).is_some()
}

/// Advances past a TypeScript type expression until the requested stop boundary at depth 0.
pub(super) fn skip_type_expr(tokens: &[Token], mut idx: usize, stop: TypeStop) -> usize {
    let mut brace_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut angle_depth = 0usize;
    let mut seen_type_token = false;

    while idx < tokens.len() {
        let tok = &tokens[idx];
        let at_top = brace_depth == 0 && paren_depth == 0 && bracket_depth == 0 && angle_depth == 0;

        if at_top {
            match stop {
                TypeStop::Param => {
                    if matches!(tok.text.as_str(), "," | ")" | "=") {
                        return idx;
                    }
                }
                TypeStop::ReturnType => {
                    if matches!(tok.text.as_str(), "=>" | "{") {
                        return idx;
                    }
                }
                TypeStop::VarDecl => {
                    if matches!(tok.text.as_str(), "=" | ";") {
                        return idx;
                    }
                    if tok.kind == TokKind::Whitespace && tok.text.contains('\n') {
                        return idx;
                    }
                }
                TypeStop::AsExpr => {
                    if seen_type_token
                        && matches!(
                            tok.text.as_str(),
                            ";" | ","
                                | ")"
                                | "]"
                                | "}"
                                | "."
                                | "?."
                                | "??"
                                | "&&"
                                | "||"
                                | "==="
                                | "!=="
                                | "=="
                                | "!="
                                | "+"
                                | "-"
                                | "*"
                                | "/"
                                | ":"
                                | "?"
                        )
                    {
                        return idx;
                    }
                    if seen_type_token && tok.kind == TokKind::Whitespace && tok.text.contains('\n')
                    {
                        return idx;
                    }
                }
            }
        }

        match tok.text.as_str() {
            "{" => brace_depth += 1,
            "}" => {
                if brace_depth == 0 {
                    return idx;
                }
                brace_depth -= 1;
            }
            "(" => paren_depth += 1,
            ")" => {
                if paren_depth == 0 {
                    return idx;
                }
                paren_depth -= 1;
            }
            "[" => bracket_depth += 1,
            "]" => {
                if bracket_depth == 0 {
                    return idx;
                }
                bracket_depth -= 1;
            }
            "<" => angle_depth += 1,
            ">" => {
                angle_depth = angle_depth.saturating_sub(1);
            }
            _ => {}
        }

        if !(matches!(tok.kind, TokKind::Whitespace | TokKind::Comment)
            || stop == TypeStop::AsExpr && matches!(tok.text.as_str(), "as" | "satisfies"))
        {
            seen_type_token = true;
        }

        idx += 1;
    }

    idx
}
