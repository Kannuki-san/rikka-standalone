const END_OF_ROW: u8 = 0;
const END: u8 = 1;
const MOVE: u8 = 2;

#[derive(Debug)]
struct Rows {
    bytes: Vec<u8>,
    stride: usize,
    width: usize,
    is_half: bool,
    x: usize,
    y: usize,
}

impl Rows {
    fn put(&mut self, pixel: u8) {
        if self.x < self.width {
            let at = self.y * self.stride;
            if self.is_half {
                if let Some(byte) = self.bytes.get_mut(at + self.x / 2) {
                    *byte |= if self.x.is_multiple_of(2) {
                        pixel << 4
                    } else {
                        pixel & 0xf
                    };
                }
            } else if let Some(byte) = self.bytes.get_mut(at + self.x) {
                *byte = pixel;
            }
        }
        self.x += 1;
    }

    fn put_part(&mut self, byte: u8, index: usize) {
        self.put(match (self.is_half, index % 2) {
            (true, 0) => byte >> 4,
            (true, _) => byte & 0xf,
            (false, _) => byte,
        });
    }
}

pub(super) fn expanded(
    runs: &[u8],
    is_half: bool,
    width: usize,
    height: usize,
    stride: usize,
) -> Vec<u8> {
    let mut rows = Rows {
        bytes: vec![0; stride * height],
        stride,
        width,
        is_half,
        x: 0,
        y: 0,
    };
    let mut rest = runs;
    while let [count, value, after @ ..] = rest {
        rest = after;
        match (*count, *value) {
            (0, END_OF_ROW) => {
                rows.x = 0;
                rows.y += 1;
            }
            (0, END) => break,
            (0, MOVE) => {
                let [right, up, after @ ..] = rest else {
                    break;
                };
                rows.x += usize::from(*right);
                rows.y += usize::from(*up);
                rest = after;
            }
            (0, count) => {
                let count = usize::from(count);
                let len = if is_half { count.div_ceil(2) } else { count };
                let Some(pixels) = rest.get(..len) else {
                    break;
                };
                for index in 0..count {
                    let byte = pixels[if is_half { index / 2 } else { index }];
                    rows.put_part(byte, index);
                }
                rest = rest.get(len.next_multiple_of(2)..).unwrap_or_default();
            }
            (count, value) => {
                for index in 0..usize::from(count) {
                    rows.put_part(value, index);
                }
            }
        }
        if rows.y >= height {
            break;
        }
    }
    rows.bytes
}
