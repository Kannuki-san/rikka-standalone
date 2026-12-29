const PAGE: isize = 10;

pub(crate) fn stepped(chosen: usize, by: isize, count: usize) -> usize {
    let count = count as isize;
    if count == 0 {
        return 0;
    }
    let to = chosen as isize + by;
    match by.unsigned_abs() > 1 {
        true => to.clamp(0, count - 1) as usize,
        false => to.rem_euclid(count) as usize,
    }
}

pub(crate) fn paged(chosen: usize, down: bool, count: usize) -> usize {
    stepped(chosen, if down { PAGE } else { -PAGE }, count)
}
