//! QRC block format. Tables follow WXRIW’s QRC decoder at 3fc579b
//! (Apache-2.0). QQ uses nonstandard S boxes, an extra bit shift on the
//! second key half, and little-endian 32-bit words. Never use for security.
use std::sync::LazyLock;
const S: [[u8; 64]; 8] = [
    [
        14, 4, 13, 1, 2, 15, 11, 8, 3, 10, 6, 12, 5, 9, 0, 7, 0, 15, 7, 4, 14, 2, 13, 1, 10, 6, 12,
        11, 9, 5, 3, 8, 4, 1, 14, 8, 13, 6, 2, 11, 15, 12, 9, 7, 3, 10, 5, 0, 15, 12, 8, 2, 4, 9,
        1, 7, 5, 11, 3, 14, 10, 0, 6, 13,
    ],
    [
        15, 1, 8, 14, 6, 11, 3, 4, 9, 7, 2, 13, 12, 0, 5, 10, 3, 13, 4, 7, 15, 2, 8, 15, 12, 0, 1,
        10, 6, 9, 11, 5, 0, 14, 7, 11, 10, 4, 13, 1, 5, 8, 12, 6, 9, 3, 2, 15, 13, 8, 10, 1, 3, 15,
        4, 2, 11, 6, 7, 12, 0, 5, 14, 9,
    ],
    [
        10, 0, 9, 14, 6, 3, 15, 5, 1, 13, 12, 7, 11, 4, 2, 8, 13, 7, 0, 9, 3, 4, 6, 10, 2, 8, 5,
        14, 12, 11, 15, 1, 13, 6, 4, 9, 8, 15, 3, 0, 11, 1, 2, 12, 5, 10, 14, 7, 1, 10, 13, 0, 6,
        9, 8, 7, 4, 15, 14, 3, 11, 5, 2, 12,
    ],
    [
        7, 13, 14, 3, 0, 6, 9, 10, 1, 2, 8, 5, 11, 12, 4, 15, 13, 8, 11, 5, 6, 15, 0, 3, 4, 7, 2,
        12, 1, 10, 14, 9, 10, 6, 9, 0, 12, 11, 7, 13, 15, 1, 3, 14, 5, 2, 8, 4, 3, 15, 0, 6, 10,
        10, 13, 8, 9, 4, 5, 11, 12, 7, 2, 14,
    ],
    [
        2, 12, 4, 1, 7, 10, 11, 6, 8, 5, 3, 15, 13, 0, 14, 9, 14, 11, 2, 12, 4, 7, 13, 1, 5, 0, 15,
        10, 3, 9, 8, 6, 4, 2, 1, 11, 10, 13, 7, 8, 15, 9, 12, 5, 6, 3, 0, 14, 11, 8, 12, 7, 1, 14,
        2, 13, 6, 15, 0, 9, 10, 4, 5, 3,
    ],
    [
        12, 1, 10, 15, 9, 2, 6, 8, 0, 13, 3, 4, 14, 7, 5, 11, 10, 15, 4, 2, 7, 12, 9, 5, 6, 1, 13,
        14, 0, 11, 3, 8, 9, 14, 15, 5, 2, 8, 12, 3, 7, 0, 4, 10, 1, 13, 11, 6, 4, 3, 2, 12, 9, 5,
        15, 10, 11, 14, 1, 7, 6, 0, 8, 13,
    ],
    [
        4, 11, 2, 14, 15, 0, 8, 13, 3, 12, 9, 7, 5, 10, 6, 1, 13, 0, 11, 7, 4, 9, 1, 10, 14, 3, 5,
        12, 2, 15, 8, 6, 1, 4, 11, 13, 12, 3, 7, 14, 10, 15, 6, 8, 0, 5, 9, 2, 6, 11, 13, 8, 1, 4,
        10, 7, 9, 5, 0, 15, 14, 2, 3, 12,
    ],
    [
        13, 2, 8, 4, 6, 15, 11, 1, 10, 9, 3, 14, 5, 0, 12, 7, 1, 15, 13, 8, 10, 3, 7, 4, 12, 5, 6,
        11, 0, 14, 9, 2, 7, 11, 4, 1, 9, 12, 14, 2, 0, 6, 10, 13, 15, 3, 5, 8, 2, 1, 14, 7, 4, 10,
        8, 13, 15, 12, 9, 0, 3, 5, 6, 11,
    ],
];
const PC1: [u8; 56] = [
    56, 48, 40, 32, 24, 16, 8, 0, 57, 49, 41, 33, 25, 17, 9, 1, 58, 50, 42, 34, 26, 18, 10, 2, 59,
    51, 43, 35, 62, 54, 46, 38, 30, 22, 14, 6, 61, 53, 45, 37, 29, 21, 13, 5, 60, 52, 44, 36, 28,
    20, 12, 4, 27, 19, 11, 3,
];
const PC2: [u8; 48] = [
    13, 16, 10, 23, 0, 4, 2, 27, 14, 5, 20, 9, 22, 18, 11, 3, 25, 7, 15, 6, 26, 19, 12, 1, 40, 51,
    30, 36, 46, 54, 29, 39, 50, 44, 32, 47, 43, 48, 38, 55, 33, 52, 45, 41, 49, 35, 28, 31,
];
const ROTATIONS: [u8; 16] = [1, 1, 2, 2, 2, 2, 2, 2, 1, 2, 2, 2, 2, 2, 2, 1];
const IP: [u8; 64] = [
    57, 49, 41, 33, 25, 17, 9, 1, 59, 51, 43, 35, 27, 19, 11, 3, 61, 53, 45, 37, 29, 21, 13, 5, 63,
    55, 47, 39, 31, 23, 15, 7, 56, 48, 40, 32, 24, 16, 8, 0, 58, 50, 42, 34, 26, 18, 10, 2, 60, 52,
    44, 36, 28, 20, 12, 4, 62, 54, 46, 38, 30, 22, 14, 6,
];
const FP: [u8; 64] = [
    39, 7, 47, 15, 55, 23, 63, 31, 38, 6, 46, 14, 54, 22, 62, 30, 37, 5, 45, 13, 53, 21, 61, 29,
    36, 4, 44, 12, 52, 20, 60, 28, 35, 3, 43, 11, 51, 19, 59, 27, 34, 2, 42, 10, 50, 18, 58, 26,
    33, 1, 41, 9, 49, 17, 57, 25, 32, 0, 40, 8, 48, 16, 56, 24,
];
const P: [u8; 32] = [
    15, 6, 19, 20, 28, 11, 27, 16, 0, 14, 22, 25, 4, 17, 30, 9, 1, 7, 23, 13, 31, 26, 2, 8, 18, 12,
    29, 5, 21, 10, 3, 24,
];

fn permute(x: u64, width: u8, table: &[u8]) -> u64 {
    table
        .iter()
        .fold(0, |acc, &p| (acc << 1) | ((x >> (width - 1 - p)) & 1))
}
fn little_words(block: &[u8]) -> u64 {
    let (a, b) = block.split_at(4);
    u64::from(u32::from_le_bytes(a.try_into().unwrap())) << 32
        | u64::from(u32::from_le_bytes(b.try_into().unwrap()))
}
fn schedule(key: &[u8], reverse: bool) -> [u64; 16] {
    let cd = permute(little_words(key), 64, &PC1);
    let (mut c, mut d) = (cd >> 28, cd & 0xfffffff);
    let mut rounds = [0; 16];
    for (i, shift) in ROTATIONS.into_iter().enumerate() {
        let rotate = |x: u64| ((x << shift) | (x >> (28 - shift))) & 0xfffffff;
        c = rotate(c);
        d = rotate(d);
        rounds[if reverse { 15 - i } else { i }] =
            permute(c << 28 | ((d << 1) & 0xfffffff), 56, &PC2);
    }
    rounds
}
static KEYS: LazyLock<[[u64; 16]; 3]> = LazyLock::new(|| {
    let key = b"!@#)(*$%123ZXC!@!@#)(NHL";
    [
        schedule(&key[16..], true),
        schedule(&key[8..16], false),
        schedule(&key[..8], true),
    ]
});
static SP: LazyLock<[[u32; 64]; 8]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        std::array::from_fn(|v| {
            let index = (v & 32) | ((v & 1) << 4) | ((v & 31) >> 1);
            permute(u64::from(S[i][index]) << (28 - 4 * i), 32, &P) as u32
        })
    })
});
fn block(word: u64, keys: &[[u64; 16]; 3]) -> u64 {
    let input = permute(word, 64, &IP);
    let (mut left, mut right) = ((input >> 32) as u32, input as u32);
    let sp = &*SP;
    for schedule in keys {
        for key in schedule {
            let mut f = 0;
            for (i, table) in sp.iter().enumerate() {
                let bits = right.rotate_left(5 + 4 * i as u32) ^ (key >> (42 - 6 * i)) as u32;
                f |= table[(bits & 63) as usize];
            }
            (left, right) = (right, left ^ f);
        }
        std::mem::swap(&mut left, &mut right);
    }
    permute(u64::from(left) << 32 | u64::from(right), 64, &FP)
}
pub(crate) fn unpack(data: &mut [u8]) {
    for b in data.chunks_exact_mut(8) {
        let out = block(little_words(b), &KEYS);
        b[..4].copy_from_slice(&((out >> 32) as u32).to_le_bytes());
        b[4..].copy_from_slice(&(out as u32).to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_format_block() {
        // Eight bytes of a zlib header from the mobile lyric service.
        let mut bytes = [0x9b, 0x3d, 0x55, 0xa3, 0xe7, 0xf6, 0x74, 0xd7];
        unpack(&mut bytes);
        assert_eq!(bytes[0], 0x78);
        assert_eq!(u16::from_be_bytes([bytes[0], bytes[1]]) % 31, 0);
    }
    #[test]
    fn xml_with_multiline_syllables() {
        use std::io::Write;
        let mut z = flate2::write::ZlibEncoder::new(vec![], Default::default());
        z.write_all(b"\xef\xbb\xbf<Lyric_1 LyricType=\"1\" LyricContent=\"[0,1000]A(0,1000)\n[1000,200]B(1000,200)\"/>").unwrap();
        let mut packed = z.finish().unwrap();
        packed.resize(packed.len().next_multiple_of(8), 0);
        let mut keys = *KEYS;
        keys.reverse();
        for key in &mut keys {
            key.reverse();
        }
        for b in packed.chunks_exact_mut(8) {
            let value = block(little_words(b), &keys);
            b[..4].copy_from_slice(&((value >> 32) as u32).to_le_bytes());
            b[4..].copy_from_slice(&(value as u32).to_le_bytes());
        }
        let raw = crate::files::qrc(&hex::encode(packed)).unwrap();
        let parsed = crate::parse(&raw, None).unwrap();
        assert_eq!(parsed.rows.len(), 2);
        assert_eq!(parsed.rows[1].start, 1000);
    }
}
