use core::ops::BitOr;

/// Puts together the flags of what holds.
pub fn flags_of<T: BitOr<Output = T> + Default>(parts: impl IntoIterator<Item = (bool, T)>) -> T {
    let held = parts.into_iter().filter(|(holds, _)| *holds);
    held.fold(T::default(), |all, (_, flag)| all | flag)
}
