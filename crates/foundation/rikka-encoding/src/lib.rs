mod decoder;
mod encoder;
mod guess;
mod utf16;

pub use decoder::{Decoded, Decoder, decode};
pub use encoder::{Unencodable, encode};
pub use encoding_rs::{
    BIG5, EUC_JP, EUC_KR, Encoding, GB18030, GBK, ISO_2022_JP, ISO_8859_2, KOI8_R, SHIFT_JIS,
    UTF_8, UTF_16BE, UTF_16LE, WINDOWS_874, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252, WINDOWS_1253,
    WINDOWS_1254, WINDOWS_1255, WINDOWS_1256, WINDOWS_1257, WINDOWS_1258,
};
pub use guess::guess;
pub use utf16::{from_utf16_bytes_lossy, to_utf16_bytes};
