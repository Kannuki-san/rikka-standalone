pub(crate) fn moved<T>(
    listed: &mut Vec<T>,
    is_moved: impl Fn(&T) -> bool,
    is_before: impl Fn(&T) -> bool,
) -> bool {
    let Some(from) = listed.iter().position(is_moved) else {
        return false;
    };
    let item = listed.remove(from);
    let to = listed.iter().position(is_before).unwrap_or(listed.len());
    listed.insert(to, item);
    to != from
}
