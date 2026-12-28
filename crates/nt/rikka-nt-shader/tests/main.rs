mod buffers;
mod numbers;
mod roots;
mod views;

fn instructions(spirv: &[u32]) -> Vec<(u32, &[u32])> {
    const HEADER_LEN: usize = 5;
    let mut rest = &spirv[HEADER_LEN..];
    let mut all = Vec::new();
    while let Some(first) = rest.first() {
        let len = (first >> 16) as usize;
        all.push((first & 0xffff, &rest[1..len]));
        rest = &rest[len..];
    }
    all
}
