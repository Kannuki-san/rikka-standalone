/// What a member or parameter is, as the generated tables name it.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Kind<'a> {
    Plain(usize, usize),
    Word,
    Objects(usize),
    Inline(&'a str),
    Choice(&'a str, usize),
    Next,
    Ignored,
    To(Target<'a>, Count, Access),
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Target<'a> {
    Words,
    Objects,
    Structures(&'a str),
    Addresses(&'a str),
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Count {
    One,
    Member(usize),
    Behind(usize),
    Through(usize, usize),
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Access {
    Read,
    Write,
}
