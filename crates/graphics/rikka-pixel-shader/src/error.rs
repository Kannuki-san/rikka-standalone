pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("line {line}: `{word}` is not available here")]
    Forbidden { word: String, line: usize },

    #[error("line {line}: write loops as `for (int i = 0; i < 8; i++)`, counting to a number")]
    Unbounded { line: usize },

    #[error(
        "line {line}: loops and calls inside each other run {turns} times for every pixel; stay below {most}"
    )]
    Endless { line: usize, turns: u64, most: u64 },

    #[error("line {line}: `{name}` calls itself, which no shader can do")]
    Recursive { name: String, line: usize },

    #[error("the program needs `float4 paint(Pixel p)` or `Surface surface(Pixel p)`")]
    NoFunction,

    #[error("the program needs `float4 paint(Place p)` to cover a surface")]
    NoCover,

    #[error(
        "line {line}: begin with `Surface {name} = {{}};`, so that what you leave out has its usual value"
    )]
    Unset { name: String, line: usize },

    #[error("`{0}` cannot name a parameter")]
    BadName(String),

    #[error("the program has no parameter `{name}`; it has {known}")]
    UnknownKnob { name: String, known: String },

    #[error("{0}")]
    Rejected(String),

    #[error("the shader compiler does not work here: {0}")]
    Unavailable(String),
}
