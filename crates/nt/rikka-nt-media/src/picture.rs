//! Brings decoded pictures into the formats programs take.

/// How the pixels of a picture lie in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Nv12,
    P010,
    Yv12,
    I420,
    Yuy2,
}

impl PixelFormat {
    /// The bytes from a row to the next.
    #[must_use]
    pub fn stride(self, width: usize) -> usize {
        match self {
            Self::P010 | Self::Yuy2 => 2 * width,
            Self::Nv12 | Self::Yv12 | Self::I420 => width,
        }
    }

    /// The bytes of a picture, whose sides are even.
    #[must_use]
    pub fn len(self, (width, height): (usize, usize)) -> usize {
        let luma = self.stride(width) * height;
        match self {
            Self::Yuy2 => luma,
            Self::Nv12 | Self::P010 | Self::Yv12 | Self::I420 => luma + luma / 2,
        }
    }
}

/// A decoded picture, with half as much colour as brightness in both
/// directions. Samples of more than eight bits take two bytes.
#[derive(Clone, Copy, Debug)]
pub struct Planes<'a> {
    pub luma: &'a [u8],
    pub chroma: [&'a [u8]; 2],
    /// The bytes from a row to the next in the first and in the others.
    pub strides: [usize; 2],
    pub size: (usize, usize),
    pub depth: u32,
}

impl Planes<'_> {
    fn is_deep(&self) -> bool {
        self.depth > 8
    }

    fn row<'a>(&self, plane: &'a [u8], stride: usize, row: usize, len: usize) -> &'a [u8] {
        let len = if self.is_deep() { 2 * len } else { len };
        &plane[row * stride..][..len]
    }

    fn narrow_row(&self, row: &[u8], to: &mut [u8]) {
        let len = if self.is_deep() {
            let shift = self.depth - 8;
            for (sample, to) in row.as_chunks().0.iter().zip(to.iter_mut()) {
                *to = (u16::from_le_bytes(*sample) >> shift) as u8;
            }
            row.len() / 2
        } else {
            to[..row.len()].copy_from_slice(row);
            row.len()
        };
        extend(to, len);
    }

    fn wide_row(&self, row: &[u8], to: &mut [u16]) {
        let len = if self.is_deep() {
            let shift = 16 - self.depth;
            for (sample, to) in row.as_chunks().0.iter().zip(to.iter_mut()) {
                *to = u16::from_le_bytes(*sample) << shift;
            }
            row.len() / 2
        } else {
            for (sample, to) in row.iter().zip(to.iter_mut()) {
                *to = u16::from(*sample) << 8;
            }
            row.len()
        };
        extend(to, len);
    }

    /// Hands `put` the picture in another format, piece by piece with where
    /// each begins. What lies between the picture and `coded`, the size of the
    /// result, continues its edges.
    ///
    /// # Errors
    ///
    /// Fails when `put` does.
    pub fn write<E>(
        &self,
        format: PixelFormat,
        coded: (usize, usize),
        mut put: impl FnMut(usize, &[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let (width, height) = self.size;
        let half = (width.div_ceil(2), height.div_ceil(2));
        let luma = |row: usize| self.row(self.luma, self.strides[0], row.min(height - 1), width);
        let chroma = |plane: usize, row: usize| {
            let row = row.min(half.1 - 1);
            self.row(self.chroma[plane], self.strides[1], row, half.0)
        };
        let stride = format.stride(coded.0);
        let chroma_at = stride * coded.1;
        let half_width = coded.0 / 2;
        match format {
            PixelFormat::Nv12 => {
                let mut line = vec![0; coded.0];
                let mut colors = [vec![0; half_width], vec![0; half_width]];
                for row in 0..coded.1 {
                    self.narrow_row(luma(row), &mut line);
                    put(row * stride, &line)?;
                }
                for row in 0..coded.1 / 2 {
                    for (plane, color) in colors.iter_mut().enumerate() {
                        self.narrow_row(chroma(plane, row), color);
                    }
                    interleave(&colors, &mut line);
                    put(chroma_at + row * stride, &line)?;
                }
            }
            PixelFormat::P010 => {
                let mut line = vec![0; coded.0];
                let mut colors = [vec![0; half_width], vec![0; half_width]];
                let mut bytes = Vec::with_capacity(stride);
                let mut store = |line: &[u16], at: usize| {
                    bytes.clear();
                    bytes.extend(line.iter().flat_map(|sample| sample.to_le_bytes()));
                    put(at, &bytes)
                };
                for row in 0..coded.1 {
                    self.wide_row(luma(row), &mut line);
                    store(&line, row * stride)?;
                }
                for row in 0..coded.1 / 2 {
                    for (plane, color) in colors.iter_mut().enumerate() {
                        self.wide_row(chroma(plane, row), color);
                    }
                    interleave(&colors, &mut line);
                    store(&line, chroma_at + row * stride)?;
                }
            }
            PixelFormat::Yv12 | PixelFormat::I420 => {
                let mut line = vec![0; coded.0];
                for row in 0..coded.1 {
                    self.narrow_row(luma(row), &mut line);
                    put(row * stride, &line)?;
                }
                let order = if format == PixelFormat::I420 {
                    [0, 1]
                } else {
                    [1, 0]
                };
                let plane_len = half_width * (coded.1 / 2);
                for (place, plane) in order.into_iter().enumerate() {
                    let start = chroma_at + place * plane_len;
                    for row in 0..coded.1 / 2 {
                        self.narrow_row(chroma(plane, row), &mut line[..half_width]);
                        put(start + row * half_width, &line[..half_width])?;
                    }
                }
            }
            PixelFormat::Yuy2 => {
                let mut line = vec![0; coded.0];
                let mut colors = [vec![0; half_width], vec![0; half_width]];
                let mut packed = vec![0; stride];
                for row in 0..coded.1 {
                    self.narrow_row(luma(row), &mut line);
                    if row % 2 == 0 {
                        for (plane, color) in colors.iter_mut().enumerate() {
                            self.narrow_row(chroma(plane, row / 2), color);
                        }
                    }
                    let (bright, _) = line.as_chunks();
                    let pairs = bright.iter().zip(colors[0].iter().zip(&colors[1]));
                    let (texels, _) = packed.as_chunks_mut();
                    for (to, ([left, right], (blue, red))) in texels.iter_mut().zip(pairs) {
                        *to = [*left, *blue, *right, *red];
                    }
                    put(row * stride, &packed)?;
                }
            }
        }
        Ok(())
    }
}

fn extend<T: Copy>(line: &mut [T], len: usize) {
    let (known, rest) = line.split_at_mut(len);
    if let Some(last) = known.last() {
        rest.fill(*last);
    }
}

fn interleave<T: Copy>([blue, red]: &[Vec<T>; 2], to: &mut [T]) {
    let (pairs, _) = to.as_chunks_mut();
    for (to, (blue, red)) in pairs.iter_mut().zip(blue.iter().zip(red)) {
        *to = [*blue, *red];
    }
}
