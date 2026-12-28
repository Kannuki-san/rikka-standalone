use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::lexer::Token;
use crate::model::{
    Backing, Constant, Direction, Field, File, Item, Kind, Method, Parameter, Type,
};
use crate::names::{escaped, pascal, snake, upper};

const RUNTIME: &str = "::rikka_android_binder";
const FIRST_CODE: u32 = 1;
const VERSION_CODE: u32 = 0x00ff_ffff;

/// What a name of a type stands for.
#[derive(Clone, Debug)]
enum Meaning {
    Interface,
    Generated(String),
    Enumeration(String),
    Known(String),
}

struct Context<'a> {
    meanings: BTreeMap<String, Meaning>,
    known: &'a BTreeMap<&'a str, &'a str>,
}

struct Scope<'a> {
    file: &'a File,
    /// The names of the items around, from the outermost on.
    around: Vec<String>,
}

pub(crate) fn generate(files: &[File], known: &BTreeMap<&str, &str>) -> String {
    let mut context = Context {
        meanings: BTreeMap::new(),
        known,
    };
    for file in files {
        for item in &file.items {
            context.learn(&file.package, item);
        }
    }
    for (name, path) in known {
        let meaning = Meaning::Known((*path).to_owned());
        context.meanings.insert((*name).to_owned(), meaning);
    }
    while context.drop_open(files) {}
    let mut packages = Module::default();
    for file in files {
        let scope = Scope {
            file,
            around: Vec::new(),
        };
        let module = packages.inner(&file.package);
        for item in &file.items {
            context.item(&scope, item, &mut module.code);
        }
    }
    let mut code = String::new();
    packages.write(&mut code);
    code
}

#[derive(Default)]
struct Module {
    code: String,
    modules: BTreeMap<String, Module>,
}

impl Module {
    fn inner(&mut self, package: &str) -> &mut Self {
        package.split('.').fold(self, |module, name| {
            module.modules.entry(escaped(name)).or_default()
        })
    }

    fn write(&self, code: &mut String) {
        code.push_str(&self.code);
        for (name, module) in &self.modules {
            let _ = writeln!(code, "pub mod {name} {{");
            module.write(code);
            code.push_str("}\n");
        }
    }
}

fn rust_path(package: &str, around: &[String], name: &str) -> String {
    let mut path = String::from("crate");
    for part in package.split('.') {
        let _ = write!(path, "::{}", escaped(part));
    }
    for outer in around {
        let _ = write!(path, "::{}", snake(outer));
    }
    let _ = write!(path, "::{name}");
    path
}

impl Context<'_> {
    fn learn(&mut self, package: &str, item: &Item) {
        let mut waiting = vec![(Vec::new(), item)];
        while let Some((around, item)) = waiting.pop() {
            let path = rust_path(package, &around, &item.name);
            let mut name = vec![package.to_owned()];
            name.extend(around.iter().cloned());
            name.push(item.name.clone());
            let meaning = match item.kind {
                Kind::Interface(_) => Some(Meaning::Interface),
                Kind::Structure(_) | Kind::Union(_) => Some(Meaning::Generated(path)),
                Kind::Enumeration(_) => Some(Meaning::Enumeration(path)),
                Kind::Declared => None,
            };
            if let Some(meaning) = meaning {
                self.meanings.insert(name.join("."), meaning);
            }
            let mut inside = around;
            inside.push(item.name.clone());
            waiting.extend(item.nested.iter().map(|nested| (inside.clone(), nested)));
        }
    }

    /// Forgets structures with fields of unknown types, which are then unknown
    /// themselves. Returns whether there were any more.
    fn drop_open(&mut self, files: &[File]) -> bool {
        let mut found = Vec::new();
        for file in files {
            let mut waiting: Vec<_> = file.items.iter().map(|item| (Vec::new(), item)).collect();
            while let Some((around, item)) = waiting.pop() {
                let mut inside: Vec<String> = around.clone();
                inside.push(item.name.clone());
                if let Kind::Structure(fields) | Kind::Union(fields) = &item.kind {
                    let scope = Scope {
                        file,
                        around: inside.clone(),
                    };
                    let name = format!("{}.{}", file.package, inside.join("."));
                    let is_open = fields
                        .iter()
                        .any(|field| self.rust_type(&scope, &field.kind).is_none());
                    if is_open && self.meanings.contains_key(&name) && !self.is_known(&name) {
                        found.push(name);
                    }
                }
                waiting.extend(item.nested.iter().map(|nested| (inside.clone(), nested)));
            }
        }
        for name in &found {
            self.meanings.remove(name);
        }
        !found.is_empty()
    }

    fn is_known(&self, name: &str) -> bool {
        self.known.contains_key(name)
    }

    fn resolve(&self, scope: &Scope<'_>, name: &str) -> Option<Meaning> {
        let package = &scope.file.package;
        let within = (0..=scope.around.len()).rev().map(|depth| {
            let mut parts = vec![package.as_str()];
            parts.extend(scope.around[..depth].iter().map(String::as_str));
            parts.push(name);
            parts.join(".")
        });
        let (outer, rest) = match name.split_once('.') {
            Some((outer, _)) => (outer, &name[outer.len()..]),
            None => (name, ""),
        };
        let imported = scope.file.imports.iter().filter_map(|import| {
            (import.rsplit('.').next() == Some(outer)).then(|| format!("{import}{rest}"))
        });
        let mut candidates = within
            .chain(imported)
            .chain([name.to_owned(), format!("android.os.{name}")]);
        candidates.find_map(|name| self.meanings.get(&name).cloned())
    }

    fn rust_type(&self, scope: &Scope<'_>, kind: &Type) -> Option<String> {
        if kind.is_array {
            let element = Type {
                is_array: false,
                ..kind.clone()
            };
            return match element.name.as_str() {
                "byte" => Some("Option<Vec<u8>>".to_owned()),
                _ => Some(format!("Vec<{}>", self.element(scope, &element)?)),
            };
        }
        let simple = match kind.name.as_str() {
            "boolean" => "bool",
            "byte" => "i8",
            "char" => "u16",
            "int" => "i32",
            "long" => "i64",
            "float" => "f32",
            "double" => "f64",
            "FileDescriptor" => "::std::os::fd::OwnedFd",
            "List" => {
                let [element] = kind.arguments.as_slice() else {
                    return None;
                };
                return Some(format!("Vec<{}>", self.element(scope, element)?));
            }
            _ => {
                let item = self.element(scope, kind)?;
                return match self.resolve(scope, &kind.name) {
                    Some(Meaning::Enumeration(path)) => Some(path),
                    _ => Some(format!("Option<{item}>")),
                };
            }
        };
        Some(simple.to_owned())
    }

    fn element(&self, scope: &Scope<'_>, kind: &Type) -> Option<String> {
        if kind.is_array {
            return None;
        }
        match kind.name.as_str() {
            "boolean" | "byte" | "char" | "int" | "long" | "float" | "double" => {
                return self.rust_type(scope, kind);
            }
            "String" => return Some("String".to_owned()),
            "CharSequence" => return Some(format!("{RUNTIME}::CharSequence")),
            "IBinder" => return Some(format!("{RUNTIME}::Binder")),
            "ParcelFileDescriptor" => return Some(format!("{RUNTIME}::ParcelFile")),
            "Map" | "List" | "void" | "FileDescriptor" => return None,
            _ => {}
        }
        match self.resolve(scope, &kind.name) {
            Some(Meaning::Interface) => Some(format!("{RUNTIME}::Binder")),
            Some(Meaning::Generated(path) | Meaning::Enumeration(path) | Meaning::Known(path)) => {
                Some(path)
            }
            None if is_named_like_interface(&kind.name) => Some(format!("{RUNTIME}::Binder")),
            _ => None,
        }
    }

    fn item(&self, scope: &Scope<'_>, item: &Item, code: &mut String) {
        let mut around = scope.around.clone();
        around.push(item.name.clone());
        let inside = Scope {
            file: scope.file,
            around: around.clone(),
        };
        let full_name = format!("{}.{}", scope.file.package, around.join("."));
        match &item.kind {
            Kind::Interface(methods) => self.interface(&inside, item, methods, &full_name, code),
            Kind::Structure(fields) if self.meanings.contains_key(&full_name) => {
                self.structure(&inside, item, fields, code);
            }
            Kind::Union(fields) if self.meanings.contains_key(&full_name) => {
                self.union(&inside, item, fields, code);
            }
            Kind::Enumeration(backing) => enumeration(item, *backing, code),
            _ => {}
        }
        let has_constants =
            !item.constants.is_empty() && !matches!(item.kind, Kind::Enumeration(_));
        if has_constants || !item.nested.is_empty() {
            let _ = writeln!(code, "pub mod {} {{", snake(&item.name));
            if has_constants {
                for constant in &item.constants {
                    self.constant(constant, code);
                }
            }
            for nested in &item.nested {
                self.item(&inside, nested, code);
            }
            code.push_str("}\n");
        }
    }

    fn constant(&self, constant: &Constant, code: &mut String) {
        let kind = match constant.kind.name.as_str() {
            "String" => "&str",
            "byte" => "i8",
            "int" => "i32",
            "long" => "i64",
            "boolean" => "bool",
            "float" => "f32",
            "double" => "f64",
            _ => return,
        };
        if constant.kind.is_array {
            return;
        }
        let value = constant.value.as_deref().unwrap_or_default();
        if !matches!(kind, "&str" | "bool") && has_name_of_other_item(value) {
            return;
        }
        let _ = writeln!(
            code,
            "pub const {}: {kind} = {};",
            upper(&constant.name),
            expression(value, kind),
        );
    }

    fn structure(&self, scope: &Scope<'_>, item: &Item, fields: &[Field], code: &mut String) {
        let name = &item.name;
        let _ = writeln!(
            code,
            "#[derive(Clone, Debug, Default)]\npub struct {name} {{"
        );
        for field in fields {
            if let Some(kind) = self.rust_type(scope, &field.kind) {
                let _ = writeln!(code, "pub {}: {kind},", snake(&field.name));
            }
        }
        let _ = writeln!(
            code,
            "}}\nimpl {RUNTIME}::Parcelable for {name} {{\n\
             fn write(&self, parcel: &mut {RUNTIME}::Writer) {{\nparcel.sized(|parcel| {{\n\
             let _ = &parcel;"
        );
        for field in fields {
            let _ = writeln!(
                code,
                "{RUNTIME}::Value::write(&self.{}, parcel);",
                snake(&field.name)
            );
        }
        let _ = writeln!(
            code,
            "}});\n}}\nfn read(parcel: &mut {RUNTIME}::Reader) -> {RUNTIME}::Result<Self> {{\n\
             parcel.sized(|parcel, end| {{\n#[allow(unused_mut)]\nlet mut value = Self::default();\n\
             let _ = (&parcel, end);"
        );
        for field in fields {
            let _ = writeln!(
                code,
                "if parcel.position() >= end {{ return Ok(value); }}\n\
                 value.{} = {RUNTIME}::Value::read(parcel)?;",
                snake(&field.name)
            );
        }
        code.push_str("Ok(value)\n})\n}\n}\n");
    }

    fn union(&self, scope: &Scope<'_>, item: &Item, fields: &[Field], code: &mut String) {
        let name = &item.name;
        let variants: Vec<_> = fields
            .iter()
            .filter_map(|field| {
                let kind = self.rust_type(scope, &field.kind)?;
                Some((pascal(&field.name), kind))
            })
            .collect();
        let _ = writeln!(code, "#[derive(Clone, Debug)]\npub enum {name} {{");
        for (variant, kind) in &variants {
            let _ = writeln!(code, "{variant}({kind}),");
        }
        let _ = writeln!(
            code,
            "}}\nimpl {RUNTIME}::Parcelable for {name} {{\n\
             fn write(&self, parcel: &mut {RUNTIME}::Writer) {{\nmatch self {{"
        );
        for (index, (variant, _)) in variants.iter().enumerate() {
            let _ = writeln!(
                code,
                "Self::{variant}(value) => {{ parcel.i32({index}); \
                 {RUNTIME}::Value::write(value, parcel); }}"
            );
        }
        let _ = writeln!(
            code,
            "}}\n}}\nfn read(parcel: &mut {RUNTIME}::Reader) -> {RUNTIME}::Result<Self> {{\n\
             Ok(match parcel.i32()? {{"
        );
        for (index, (variant, _)) in variants.iter().enumerate() {
            let _ = writeln!(
                code,
                "{index} => Self::{variant}({RUNTIME}::Value::read(parcel)?),"
            );
        }
        let _ = writeln!(
            code,
            "_ => return Err({RUNTIME}::Error::Parcel),\n}})\n}}\n}}"
        );
    }

    fn interface(
        &self,
        scope: &Scope<'_>,
        item: &Item,
        methods: &[Method],
        full_name: &str,
        code: &mut String,
    ) {
        let name = &item.name;
        let stability = if item.is_stable {
            "Interface"
        } else {
            "System"
        };
        let shapes: Vec<_> = methods
            .iter()
            .map(|method| (method, self.shape(scope, method)))
            .collect();
        let _ = writeln!(
            code,
            "/// Answers `{full_name}`. Methods nobody wrote give back\n\
             /// zero or nothing, and leave a note in the log.\n\
             #[allow(unused_variables, clippy::too_many_arguments, clippy::type_complexity)]\n\
             pub trait {name}: Send + Sync + 'static {{"
        );
        if item.is_stable {
            code.push_str(
                "/// Which version of the interface is spoken.\nconst INTERFACE_VERSION: i32;\n",
            );
        }
        for (method, shape) in &shapes {
            let rust_name = snake(&method.name);
            let note = format!(
                "{RUNTIME}::note_unanswered(\"{full_name}\", \"{}\");",
                method.name
            );
            let _ = match shape {
                Some(shape) => writeln!(
                    code,
                    "fn {rust_name}(&self, caller: {RUNTIME}::Caller{}) -> {RUNTIME}::Result<{}> \
                     {{ {note} {} }}",
                    shape.parameters(""),
                    shape.result(),
                    shape.nothing(full_name, &method.name),
                ),
                None => writeln!(
                    code,
                    "fn {rust_name}(&self, caller: {RUNTIME}::Caller, data: &mut {RUNTIME}::Reader, \
                     answer: &mut {RUNTIME}::Writer) -> {RUNTIME}::Result<()> \
                     {{ {note} {} Ok(()) }}",
                    self.nothing(scope, method),
                ),
            };
        }
        let version = match item.is_stable {
            true => format!(
                "if call.code == {VERSION_CODE} {{\nlet mut answer = {RUNTIME}::Writer::new();\n\
                 answer.status(None);\nanswer.i32(T::INTERFACE_VERSION);\nreturn Ok(answer);\n}}\n"
            ),
            false => String::new(),
        };
        let _ = writeln!(
            code,
            "}}\n/// Makes an answer to `{full_name}` callable.\n#[derive(Debug)]\n\
             pub struct {name}Server<T>(pub T);\n\
             impl<T: {name}> {RUNTIME}::Object for {name}Server<T> {{\n\
             fn descriptor(&self) -> &str {{ \"{full_name}\" }}\n\
             fn stability(&self) -> {RUNTIME}::Stability {{ {RUNTIME}::Stability::{stability} }}\n\
             #[allow(unused_variables, unused_mut)]\n\
             fn transact(&self, mut call: {RUNTIME}::Call) \
             -> {RUNTIME}::Result<{RUNTIME}::Writer> {{\n{version}\
             let caller = call.caller;\nlet mut answer = {RUNTIME}::Writer::new();\n\
             let name = method_name(call.code);\n\
             if name.is_none() {{ return Err({RUNTIME}::Error::UnknownTransaction(call.code)); }}\n\
             call.data.interface()?;\nlet data = &mut call.data;\n\
             {RUNTIME}::trace(\"{full_name}\", name, caller);\nanswer.status(None);\n\
             match call.code {{"
        );
        for (method, shape) in &shapes {
            let rust_name = snake(&method.name);
            let _ = write!(code, "{} => {{", FIRST_CODE + method.number);
            match shape {
                Some(shape) => {
                    for (index, slot) in shape.slots.iter().enumerate() {
                        let _ = match slot.direction {
                            Direction::Out if !slot.is_array => Ok(()),
                            Direction::Out => {
                                write!(code, "let value{index} = data.i32()?.max(0) as usize;")
                            }
                            _ => write!(
                                code,
                                "let value{index}: {} = {RUNTIME}::Value::read(data)?;",
                                slot.kind
                            ),
                        };
                    }
                    let _ = write!(code, "let result = {name}::{rust_name}(&self.0, caller");
                    for (index, slot) in shape.slots.iter().enumerate() {
                        if slot.is_given() {
                            let _ = write!(code, ", value{index}");
                        }
                    }
                    code.push_str(")?;");
                    match shape.results.as_slice() {
                        [] => {}
                        [_] => {
                            let _ = write!(code, "{RUNTIME}::Value::write(&result, &mut answer);");
                        }
                        results => {
                            for index in 0..results.len() {
                                let _ = write!(
                                    code,
                                    "{RUNTIME}::Value::write(&result.{index}, &mut answer);"
                                );
                            }
                        }
                    }
                }
                None => {
                    let _ = write!(
                        code,
                        "{name}::{rust_name}(&self.0, caller, data, &mut answer)?;"
                    );
                }
            }
            code.push_str("}\n");
        }
        code.push_str("_ => {}\n}\nreturn Ok(answer);\n");
        code.push_str("fn method_name(code: u32) -> Option<&'static str> {\nmatch code {\n");
        for (method, _) in &shapes {
            let _ = writeln!(
                code,
                "{} => Some(\"{}\"),",
                FIRST_CODE + method.number,
                method.name
            );
        }
        let _ = writeln!(
            code,
            "_ => None,\n}}\n}}\n}}\n}}\n/// Calls `{full_name}`.\n\
             #[derive(Clone, Debug, PartialEq, Eq, Hash)]\n\
             pub struct {name}Proxy(pub {RUNTIME}::Binder);\n\
             #[allow(clippy::too_many_arguments, clippy::type_complexity)]\nimpl {name}Proxy {{"
        );
        for (method, shape) in &shapes {
            self.call(method, shape.as_ref(), full_name, code);
        }
        code.push_str("}\n");
    }

    fn call(&self, method: &Method, shape: Option<&Shape>, full_name: &str, code: &mut String) {
        let rust_name = snake(&method.name);
        let number = FIRST_CODE + method.number;
        let begin = format!(
            "#[allow(unused_mut)]\nlet mut data = {RUNTIME}::Writer::for_interface(\"{full_name}\");"
        );
        let Some(shape) = shape else {
            let _ = writeln!(
                code,
                "pub fn {rust_name}(&self, write: impl FnOnce(&mut {RUNTIME}::Writer)) \
                 -> {RUNTIME}::Result<{RUNTIME}::Reader> {{\n{begin}\nwrite(&mut data);"
            );
            let _ = match method.is_one_way {
                true => writeln!(
                    code,
                    "self.0.notify({number}, data)?;\nOk({RUNTIME}::Reader::empty())\n}}"
                ),
                false => writeln!(
                    code,
                    "let mut answer = self.0.call({number}, data)?;\nanswer.status()?;\n\
                     Ok(answer)\n}}"
                ),
            };
            return;
        };
        let _ = writeln!(
            code,
            "pub fn {rust_name}(&self{}) -> {RUNTIME}::Result<{}> {{\n{begin}",
            shape.parameters("&"),
            shape.result(),
        );
        for slot in &shape.slots {
            let _ = match slot.direction {
                Direction::Out if !slot.is_array => Ok(()),
                Direction::Out => writeln!(code, "data.i32({} as i32);", slot.name),
                _ => writeln!(code, "{RUNTIME}::Value::write({}, &mut data);", slot.name),
            };
        }
        if method.is_one_way {
            let _ = writeln!(code, "self.0.notify({number}, data)\n}}");
            return;
        }
        let _ = writeln!(
            code,
            "#[allow(unused_mut)]\nlet mut answer = self.0.call({number}, data)?;\n\
             answer.status()?;"
        );
        let read = format!("{RUNTIME}::Value::read(&mut answer)?");
        let _ = match shape.results.len() {
            0 => writeln!(code, "Ok(())\n}}"),
            1 => writeln!(code, "Ok({read})\n}}"),
            count => writeln!(code, "Ok(({}))\n}}", vec![read; count].join(", ")),
        };
    }

    /// Code that writes zero or nothing for all a method gives back.
    fn nothing(&self, scope: &Scope<'_>, method: &Method) -> String {
        let changed = method
            .parameters
            .iter()
            .filter(|parameter| parameter.direction != Direction::In)
            .map(|parameter| &parameter.field.kind);
        let result = Some(&method.result).filter(|result| !result.is_nothing());
        let write = |kind: &Type| match kind.name.as_str() {
            _ if kind.is_array => "answer.i32(-1);",
            "String" | "Map" | "List" => "answer.i32(-1);",
            "long" => "answer.i64(0);",
            "double" => "answer.f64(0.0);",
            "IBinder" => "answer.binder(None);",
            name if matches!(self.resolve(scope, name), Some(Meaning::Interface)) => {
                "answer.binder(None);"
            }
            name if is_named_like_interface(name) => "answer.binder(None);",
            _ => "answer.i32(0);",
        };
        result.into_iter().chain(changed).map(write).collect()
    }

    fn shape(&self, scope: &Scope<'_>, method: &Method) -> Option<Shape> {
        let slot = |parameter: &Parameter| {
            Some(Slot {
                name: match snake(&parameter.field.name).as_str() {
                    name @ ("data" | "answer" | "caller" | "self") => format!("{name}_"),
                    name => name.to_owned(),
                },
                kind: self.rust_type(scope, &parameter.field.kind)?,
                direction: parameter.direction,
                is_array: parameter.field.kind.is_array,
            })
        };
        let slots = method
            .parameters
            .iter()
            .map(slot)
            .collect::<Option<Vec<_>>>()?;
        let mut results = Vec::new();
        if !method.result.is_nothing() {
            results.push(self.rust_type(scope, &method.result)?);
        }
        let changed = slots.iter().filter(|slot| slot.direction != Direction::In);
        results.extend(changed.map(|slot| slot.kind.clone()));
        Some(Shape { slots, results })
    }
}

struct Slot {
    name: String,
    kind: String,
    direction: Direction,
    is_array: bool,
}

impl Slot {
    fn is_given(&self) -> bool {
        self.direction != Direction::Out || self.is_array
    }
}

/// A method whose types are all known.
struct Shape {
    slots: Vec<Slot>,
    results: Vec<String>,
}

impl Shape {
    fn parameters(&self, reference: &str) -> String {
        let mut parameters = String::new();
        for slot in self.slots.iter().filter(|slot| slot.is_given()) {
            let _ = match slot.direction {
                Direction::Out => write!(parameters, ", {}: usize", slot.name),
                _ => write!(parameters, ", {}: {reference}{}", slot.name, slot.kind),
            };
        }
        parameters
    }

    /// What a method nobody wrote gives back.
    fn nothing(&self, interface: &str, method: &str) -> String {
        match self
            .results
            .iter()
            .any(|result| result.ends_with("OwnedFd"))
        {
            true => format!("Err({RUNTIME}::Error::unanswered(\"{interface}\", \"{method}\"))"),
            false => "Ok(Default::default())".to_owned(),
        }
    }

    fn result(&self) -> String {
        match self.results.as_slice() {
            [] => "()".to_owned(),
            [one] => one.clone(),
            more => format!("({})", more.join(", ")),
        }
    }
}

fn is_named_like_interface(name: &str) -> bool {
    let name = name.rsplit('.').next().unwrap_or(name);
    let mut letters = name.chars();
    letters.next() == Some('I')
        && letters.next().is_some_and(char::is_uppercase)
        && letters.next().is_some_and(char::is_lowercase)
}

fn has_name_of_other_item(tokens: &[Token]) -> bool {
    tokens
        .iter()
        .any(|token| matches!(token, Token::Name(name) if name.contains('.')))
}

fn enumeration(item: &Item, backing: Backing, code: &mut String) {
    let name = &item.name;
    let kind = match backing {
        Backing::Byte => "i8",
        Backing::Int => "i32",
        Backing::Long => "i64",
    };
    let _ = writeln!(
        code,
        "#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]\n\
         pub struct {name}(pub {kind});\nimpl {name} {{"
    );
    let mut before: Option<String> = None;
    for constant in &item.constants {
        let value = match (&constant.value, &before) {
            (Some(value), _) => format!("({})", enumeration_value(value, kind, name)),
            (None, Some(before)) => format!("Self::{before}.0 + 1"),
            (None, None) => "0".to_owned(),
        };
        let own = upper(&constant.name);
        let _ = writeln!(code, "pub const {own}: Self = Self({value});");
        before = Some(own);
    }
    let _ = writeln!(
        code,
        "}}\nimpl {RUNTIME}::Value for {name} {{\n\
         fn write(&self, parcel: &mut {RUNTIME}::Writer) {{ {RUNTIME}::Value::write(&self.0, parcel); }}\n\
         fn read(parcel: &mut {RUNTIME}::Reader) -> {RUNTIME}::Result<Self> {{ \
         {RUNTIME}::Value::read(parcel).map(Self) }}\n}}\n\
         impl {RUNTIME}::Element for {name} {{\n\
         fn write_element(&self, parcel: &mut {RUNTIME}::Writer) {{ {RUNTIME}::Value::write(self, parcel); }}\n\
         fn read_element(parcel: &mut {RUNTIME}::Reader) -> {RUNTIME}::Result<Self> {{ \
         {RUNTIME}::Value::read(parcel) }}\n}}"
    );
}

/// The value of a constant of the enumeration `own`, which may be told by those
/// of others in its package.
fn enumeration_value(tokens: &[Token], kind: &str, own: &str) -> String {
    tokens
        .iter()
        .map(|token| match token {
            Token::Name(name) => {
                let (owner, constant) = name.rsplit_once('.').unwrap_or((own, name));
                let owner = owner.rsplit('.').next().unwrap_or(owner);
                let owner = if owner == own { "Self" } else { owner };
                format!("{owner}::{}.0", upper(constant))
            }
            token => expression(std::slice::from_ref(token), kind),
        })
        .collect::<Vec<_>>()
        .join("")
}

fn expression(tokens: &[Token], kind: &str) -> String {
    let mut code = String::new();
    for token in tokens {
        match token {
            Token::Name(name) if matches!(name.as_str(), "true" | "false") => code.push_str(name),
            Token::Name(name) => code.push_str(&upper(name)),
            Token::Text(text) => code.push_str(text),
            Token::Symbol('~') => code.push('!'),
            Token::Symbol(symbol) => code.push(*symbol),
            Token::Number(number) => code.push_str(&number_of(number, kind)),
        }
    }
    code
}

fn number_of(number: &str, kind: &str) -> String {
    let is_hexadecimal = number.starts_with("0x") || number.starts_with("0X");
    let digits = number.trim_end_matches(['L', 'l']).replace("u8", "");
    match kind {
        "f32" | "f64" => {
            let digits = digits.trim_end_matches(['f', 'F']);
            match digits.contains('.') {
                true => digits.to_owned(),
                false => format!("{digits}.0"),
            }
        }
        _ if is_hexadecimal => {
            let value = u64::from_str_radix(&digits[2..], 16).unwrap_or_default();
            match kind {
                "i8" => (value as i8).to_string(),
                "i32" => (value as i32).to_string(),
                _ => (value as i64).to_string(),
            }
        }
        _ => digits,
    }
}
