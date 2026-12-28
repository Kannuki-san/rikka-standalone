use std::arch::x86_64::{
    __m128i, _mm_aesdeclast_si128, _mm_aesenc_si128, _mm_aesenclast_si128, _mm_aesimc_si128,
    _mm_clmulepi64_si128, _mm_set_epi64x, _mm_setzero_si128,
};

use crate::op::VectorKind as K;

/// Multiplies without carries.
pub(crate) fn multiply_bits(left: u64, right: u64) -> u64 {
    let bits = (0..8).filter(|bit| right >> bit & 1 != 0);
    bits.fold(0, |product, bit| product ^ left << bit)
}

fn vector(value: u128) -> __m128i {
    unsafe { std::mem::transmute(value) }
}

fn number(value: __m128i) -> u128 {
    unsafe { std::mem::transmute(value) }
}

pub(crate) fn multiply_bits_wide(left: u64, right: u64) -> u128 {
    #[target_feature(enable = "pclmulqdq")]
    fn multiply(left: u64, right: u64) -> __m128i {
        let of = |value: u64| _mm_set_epi64x(0, value as i64);
        _mm_clmulepi64_si128::<0>(of(left), of(right))
    }
    number(unsafe { multiply(left, right) })
}

#[target_feature(enable = "aes")]
fn cipher(kind: K, state: __m128i, key: __m128i) -> __m128i {
    let nothing = _mm_setzero_si128();
    let mixed = vector(number(state) ^ number(key));
    match kind {
        K::AesEncrypt => _mm_aesenclast_si128(mixed, nothing),
        K::AesDecrypt => _mm_aesdeclast_si128(mixed, nothing),
        K::AesMixColumns => _mm_aesenc_si128(_mm_aesdeclast_si128(key, nothing), nothing),
        _ => _mm_aesimc_si128(key),
    }
}

fn word(value: u128, index: u32) -> u32 {
    (value >> (index * 32)) as u32
}

fn words(value: impl Fn(u32) -> u32) -> u128 {
    (0..4).fold(0, |all, index| {
        all | u128::from(value(index)) << (index * 32)
    })
}

const fn choose(x: u32, y: u32, z: u32) -> u32 {
    (y ^ z) & x ^ z
}

const fn majority(x: u32, y: u32, z: u32) -> u32 {
    x & y | (x | y) & z
}

/// Does what the ciphers and digests are made of.
pub(crate) fn digest(kind: K, d: u128, n: u128, m: u128) -> u128 {
    match kind {
        K::AesEncrypt | K::AesDecrypt | K::AesMixColumns | K::AesInverseMixColumns => {
            number(unsafe { cipher(kind, vector(d), vector(n)) })
        }
        K::Sha1Choose => hash1(d, n as u32, m, choose),
        K::Sha1Parity => hash1(d, n as u32, m, |x, y, z| x ^ y ^ z),
        K::Sha1Majority => hash1(d, n as u32, m, majority),
        K::Sha1Schedule0 => (d >> 64 | n << 64) ^ d ^ m,
        K::Sha1Hash => (n as u32).rotate_left(30).into(),
        K::Sha1Schedule1 => {
            let mixed = d ^ n >> 32;
            words(|index| {
                let turned = word(mixed, index).rotate_left(1);
                match index {
                    3 => turned ^ word(mixed, 0).rotate_left(2),
                    _ => turned,
                }
            })
        }
        K::Sha256Hash => hash256(d, n, m).0,
        K::Sha256Hash2 => hash256(n, d, m).1,
        K::Sha256Schedule0 => {
            let next = d >> 32 | n << 96;
            words(|index| {
                let value = word(next, index);
                let mixed = value.rotate_right(7) ^ value.rotate_right(18) ^ value >> 3;
                mixed.wrapping_add(word(d, index))
            })
        }
        K::Sha256Schedule1 => {
            let next = n >> 32 | m << 96;
            let mut result = [0_u32; 4];
            for index in 0..4 {
                let value = match index {
                    0 | 1 => word(m, index + 2),
                    _ => result[index as usize - 2],
                };
                let mixed = value.rotate_right(17) ^ value.rotate_right(19) ^ value >> 10;
                result[index as usize] = mixed
                    .wrapping_add(word(d, index))
                    .wrapping_add(word(next, index));
            }
            words(|index| result[index as usize])
        }
        _ => 0,
    }
}

fn hash1(mut x: u128, mut y: u32, w: u128, join: impl Fn(u32, u32, u32) -> u32) -> u128 {
    for index in 0..4 {
        let joined = join(word(x, 1), word(x, 2), word(x, 3));
        y = y
            .wrapping_add(word(x, 0).rotate_left(5))
            .wrapping_add(joined)
            .wrapping_add(word(w, index));
        let turned = u128::from(word(x, 1).rotate_left(30));
        x = x & !(0xffff_ffff << 32) | turned << 32;
        let top = word(x, 3);
        x = x << 32 | u128::from(y);
        y = top;
    }
    x
}

fn hash256(mut x: u128, mut y: u128, w: u128) -> (u128, u128) {
    const TOP: u32 = 96;
    const REST: u128 = (1 << TOP) - 1;
    for index in 0..4 {
        let (first, start) = (word(y, 0), word(x, 0));
        let chosen = choose(first, word(y, 1), word(y, 2));
        let major = majority(start, word(x, 1), word(x, 2));
        let sum1 = first.rotate_right(6) ^ first.rotate_right(11) ^ first.rotate_right(25);
        let sum0 = start.rotate_right(2) ^ start.rotate_right(13) ^ start.rotate_right(22);
        let step = word(y, 3)
            .wrapping_add(sum1)
            .wrapping_add(chosen)
            .wrapping_add(word(w, index));
        let last = step.wrapping_add(word(x, 3));
        let next = step.wrapping_add(sum0).wrapping_add(major);
        (x, y) = (
            (x & REST) << 32 | u128::from(next),
            (y & REST) << 32 | u128::from(last),
        );
    }
    (x, y)
}
