use crate::lexer::{Placed, Token, tokens};
use crate::model::{
    Backing, Constant, Direction, Field, File, Item, Kind, Method, Parameter, Type,
};
use crate::{Error, Result};

/// What annotations say.
#[derive(Default)]
struct Notes {
    backing: Option<Backing>,
    is_stable: bool,
}

struct Parser {
    tokens: Vec<Placed>,
    at: usize,
}

pub(crate) fn parse(text: &str) -> Result<File> {
    let mut parser = Parser {
        tokens: tokens(text)?,
        at: 0,
    };
    let mut file = File::default();
    while parser.peek().is_some() {
        if parser.accept_name("package") {
            file.package = parser.name()?;
            parser.expect(';')?;
        } else if parser.accept_name("import") {
            file.imports.push(parser.name()?);
            parser.expect(';')?;
        } else {
            file.items.push(parser.item()?);
        }
    }
    Ok(file)
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at).map(|placed| &placed.token)
    }

    fn next(&mut self) -> Result<Token> {
        let token = self.peek().cloned().ok_or(Error::End)?;
        self.at += 1;
        Ok(token)
    }

    fn unexpected(&self) -> Error {
        match self.tokens.get(self.at.saturating_sub(1)) {
            Some(placed) => Error::Unexpected {
                line: placed.line,
                found: format!("{:?}", placed.token),
            },
            None => Error::End,
        }
    }

    fn accept(&mut self, symbol: char) -> bool {
        let is_next = self.peek() == Some(&Token::Symbol(symbol));
        self.at += usize::from(is_next);
        is_next
    }

    fn accept_name(&mut self, name: &str) -> bool {
        let is_next = matches!(self.peek(), Some(Token::Name(next)) if next == name);
        self.at += usize::from(is_next);
        is_next
    }

    fn expect(&mut self, symbol: char) -> Result<()> {
        match self.next()? {
            Token::Symbol(next) if next == symbol => Ok(()),
            _ => Err(self.unexpected()),
        }
    }

    fn name(&mut self) -> Result<String> {
        match self.next()? {
            Token::Name(name) => Ok(name),
            _ => Err(self.unexpected()),
        }
    }

    /// Takes in annotations, of which most mean nothing here.
    fn annotations(&mut self) -> Result<Notes> {
        let mut notes = Notes::default();
        while self.accept('@') {
            let name = self.name()?;
            let is_backing = name == "Backing";
            notes.is_stable |= name == "VintfStability";
            if !self.accept('(') {
                continue;
            }
            let mut depth = 1;
            while depth > 0 {
                match self.next()? {
                    Token::Symbol('(') => depth += 1,
                    Token::Symbol(')') => depth -= 1,
                    Token::Text(text) if is_backing => {
                        notes.backing = match text.trim_matches('"') {
                            "byte" => Some(Backing::Byte),
                            "int" => Some(Backing::Int),
                            "long" => Some(Backing::Long),
                            _ => return Err(self.unexpected()),
                        };
                    }
                    _ => {}
                }
            }
        }
        Ok(notes)
    }

    fn item(&mut self) -> Result<Item> {
        let notes = self.annotations()?;
        let is_one_way = self.accept_name("oneway");
        let mut item = match self.name()?.as_str() {
            "interface" => self.interface(is_one_way),
            "parcelable" => self.parcelable(),
            "union" => self.fields(Kind::Union),
            "enum" => self.enumeration(notes.backing.unwrap_or(Backing::Byte)),
            _ => Err(self.unexpected()),
        }?;
        item.is_stable = notes.is_stable;
        Ok(item)
    }

    fn begins_item(&self) -> bool {
        const KEYWORDS: [&str; 5] = ["interface", "parcelable", "union", "enum", "oneway"];
        let mut at = self.at;
        let token = |at: usize| self.tokens.get(at).map(|placed| &placed.token);
        while token(at) == Some(&Token::Symbol('@')) {
            at += 2;
            if token(at) == Some(&Token::Symbol('(')) {
                let mut depth = 0;
                loop {
                    match token(at) {
                        Some(Token::Symbol('(')) => depth += 1,
                        Some(Token::Symbol(')')) => depth -= 1,
                        None => return false,
                        _ => {}
                    }
                    at += 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
        }
        let is_followed_by_name = matches!(token(at + 1), Some(Token::Name(_)));
        match token(at) {
            Some(Token::Name(name)) if name == "oneway" => {
                matches!(token(at + 1), Some(Token::Name(next)) if next == "interface")
            }
            Some(Token::Name(name)) => is_followed_by_name && KEYWORDS.contains(&name.as_str()),
            _ => false,
        }
    }

    fn interface(&mut self, is_one_way: bool) -> Result<Item> {
        let name = self.name()?;
        let mut item = Item {
            name,
            kind: Kind::Declared,
            constants: Vec::new(),
            nested: Vec::new(),
            is_stable: false,
        };
        let mut methods = Vec::new();
        if self.accept(';') {
            return Ok(item);
        }
        self.expect('{')?;
        while !self.accept('}') {
            if self.begins_item() {
                item.nested.push(self.item()?);
                continue;
            }
            self.annotations()?;
            if self.accept_name("const") {
                item.constants.push(self.constant()?);
                continue;
            }
            let method = self.method(is_one_way, methods.len() as u32)?;
            methods.push(method);
        }
        item.kind = Kind::Interface(methods);
        Ok(item)
    }

    fn method(&mut self, is_one_way: bool, ordinal: u32) -> Result<Method> {
        let is_one_way = self.accept_name("oneway") || is_one_way;
        self.annotations()?;
        let result = self.kind()?;
        let name = self.name()?;
        self.expect('(')?;
        let mut parameters = Vec::new();
        while !self.accept(')') {
            self.annotations()?;
            let direction = if self.accept_name("in") {
                Direction::In
            } else if self.accept_name("out") {
                Direction::Out
            } else if self.accept_name("inout") {
                Direction::Both
            } else {
                Direction::In
            };
            let field = self.field()?;
            parameters.push(Parameter { direction, field });
            self.accept(',');
        }
        let number = match self.accept('=') {
            true => match self.next()? {
                Token::Number(number) => number.parse().map_err(|_| self.unexpected())?,
                _ => return Err(self.unexpected()),
            },
            false => ordinal,
        };
        self.expect(';')?;
        Ok(Method {
            name,
            number,
            is_one_way,
            result,
            parameters,
        })
    }

    fn field(&mut self) -> Result<Field> {
        self.annotations()?;
        let mut kind = self.kind()?;
        let name = self.name()?;
        kind.is_array |= self.array()?;
        Ok(Field { name, kind })
    }

    fn array(&mut self) -> Result<bool> {
        let mut is_array = false;
        while self.accept('[') {
            is_array = true;
            while !self.accept(']') {
                self.next()?;
            }
        }
        Ok(is_array)
    }

    fn kind(&mut self) -> Result<Type> {
        self.annotations()?;
        let name = self.name()?;
        let mut arguments = Vec::new();
        if self.accept('<') {
            while !self.accept('>') {
                arguments.push(self.kind()?);
                self.accept(',');
            }
        }
        self.annotations()?;
        Ok(Type {
            name,
            arguments,
            is_array: self.array()?,
        })
    }

    fn constant(&mut self) -> Result<Constant> {
        let field = self.field()?;
        self.expect('=')?;
        let value = Some(self.expression(&[';'])?);
        self.expect(';')?;
        Ok(Constant {
            name: field.name,
            kind: field.kind,
            value,
        })
    }

    fn expression(&mut self, ends: &[char]) -> Result<Vec<Token>> {
        let mut depth = 0;
        let mut tokens = Vec::new();
        loop {
            match self.peek().ok_or(Error::End)? {
                Token::Symbol(symbol) if depth == 0 && ends.contains(symbol) => return Ok(tokens),
                Token::Symbol('(' | '{' | '[') => depth += 1,
                Token::Symbol(')' | '}' | ']') => depth -= 1,
                _ => {}
            }
            tokens.push(self.next()?);
        }
    }

    fn parcelable(&mut self) -> Result<Item> {
        let start = self.at;
        let name = self.name()?;
        if self.peek() == Some(&Token::Symbol('{')) {
            self.at = start;
            return self.fields(Kind::Structure);
        }
        while !self.accept(';') {
            self.next()?;
        }
        Ok(Item {
            name,
            kind: Kind::Declared,
            constants: Vec::new(),
            nested: Vec::new(),
            is_stable: false,
        })
    }

    fn fields(&mut self, kind: fn(Vec<Field>) -> Kind) -> Result<Item> {
        let name = self.name()?;
        self.expect('{')?;
        let mut fields = Vec::new();
        let mut constants = Vec::new();
        let mut nested = Vec::new();
        while !self.accept('}') {
            if self.begins_item() {
                nested.push(self.item()?);
                continue;
            }
            self.annotations()?;
            if self.accept_name("const") {
                constants.push(self.constant()?);
                continue;
            }
            fields.push(self.field()?);
            if self.accept('=') {
                self.expression(&[';'])?;
            }
            self.expect(';')?;
        }
        Ok(Item {
            name,
            kind: kind(fields),
            constants,
            nested,
            is_stable: false,
        })
    }

    fn enumeration(&mut self, backing: Backing) -> Result<Item> {
        let name = self.name()?;
        self.expect('{')?;
        let mut constants = Vec::new();
        while !self.accept('}') {
            self.annotations()?;
            let constant = self.name()?;
            let value = match self.accept('=') {
                true => Some(self.expression(&[',', '}'])?),
                false => None,
            };
            constants.push(Constant {
                name: constant,
                kind: Type {
                    name: name.clone(),
                    arguments: Vec::new(),
                    is_array: false,
                },
                value,
            });
            self.accept(',');
        }
        Ok(Item {
            name,
            kind: Kind::Enumeration(backing),
            constants,
            nested: Vec::new(),
            is_stable: false,
        })
    }
}
