use crate::{Error, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Token {
    Name(String),
    Number(String),
    Text(String),
    Symbol(char),
}

#[derive(Clone, Debug)]
pub(crate) struct Placed {
    pub(crate) token: Token,
    pub(crate) line: usize,
}

pub(crate) fn tokens(text: &str) -> Result<Vec<Placed>> {
    let mut tokens = Vec::new();
    let mut rest = text;
    let mut line = 1;
    while let Some(first) = rest.chars().next() {
        let len = if first.is_whitespace() {
            first.len_utf8()
        } else if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            rest.find("*/").ok_or(Error::End)? + 2
        } else {
            let (token, len) = token(rest, first, line)?;
            tokens.push(Placed { token, line });
            len
        };
        line += rest[..len].matches('\n').count();
        rest = &rest[len..];
    }
    Ok(tokens)
}

fn token(rest: &str, first: char, line: usize) -> Result<(Token, usize)> {
    let span = |is_part: fn(char) -> bool| rest.find(|c| !is_part(c)).unwrap_or(rest.len());
    if first.is_ascii_alphabetic() || first == '_' {
        let len = span(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
        return Ok((Token::Name(rest[..len].to_owned()), len));
    }
    if first.is_ascii_digit() {
        let len = span(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_');
        return Ok((Token::Number(rest[..len].to_owned()), len));
    }
    if first == '"' || first == '\'' {
        let len = rest[1..].find(first).ok_or(Error::End)? + 2;
        return Ok((Token::Text(rest[..len].to_owned()), len));
    }
    if "{}()<>[];,=@+-*/%&|^~!:?.".contains(first) {
        return Ok((Token::Symbol(first), 1));
    }
    Err(Error::Unexpected {
        line,
        found: first.to_string(),
    })
}
