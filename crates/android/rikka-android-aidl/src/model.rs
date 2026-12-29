use crate::lexer::Token;

#[derive(Clone, Debug, Default)]
pub(crate) struct File {
    pub(crate) package: String,
    pub(crate) imports: Vec<String>,
    pub(crate) items: Vec<Item>,
}

#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub(crate) name: String,
    pub(crate) kind: Kind,
    pub(crate) constants: Vec<Constant>,
    pub(crate) nested: Vec<Item>,
    pub(crate) is_stable: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum Kind {
    Interface(Vec<Method>),
    Structure(Vec<Field>),
    Union(Vec<Field>),
    Enumeration(Backing),
    Declared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Backing {
    Byte,
    Int,
    Long,
}

#[derive(Clone, Debug)]
pub(crate) struct Constant {
    pub(crate) name: String,
    pub(crate) kind: Type,
    pub(crate) value: Option<Vec<Token>>,
}

#[derive(Clone, Debug)]
pub(crate) struct Method {
    pub(crate) name: String,
    pub(crate) number: u32,
    pub(crate) is_one_way: bool,
    pub(crate) result: Type,
    pub(crate) parameters: Vec<Parameter>,
}

#[derive(Clone, Debug)]
pub(crate) struct Parameter {
    pub(crate) direction: Direction,
    pub(crate) field: Field,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    In,
    Out,
    Both,
}

#[derive(Clone, Debug)]
pub(crate) struct Field {
    pub(crate) name: String,
    pub(crate) kind: Type,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Type {
    pub(crate) name: String,
    pub(crate) arguments: Vec<Type>,
    pub(crate) is_array: bool,
}

impl Type {
    pub(crate) fn is_nothing(&self) -> bool {
        self.name == "void" && !self.is_array
    }
}
