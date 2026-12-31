//! `CompressionStream` y `DecompressionStream`: gzip, deflate y deflate suelto.
use miniz_oxide::{deflate, inflate};

/// Lo más que se deja crecer algo al abrirlo.
const MOST: usize = 256 << 20;

fn sum(b: &[u8]) -> u32 {
    static TABLE: std::sync::LazyLock<[u32; 256]> = std::sync::LazyLock::new(|| std::array::from_fn(|i| (0..8).fold(i as u32, |c, _| if c & 1 == 1 { c >> 1 ^ 0xedb8_8320 } else { c >> 1 })));
    !b.iter().fold(!0u32, |c, b| TABLE[(c as u8 ^ b) as usize] ^ c >> 8)
}

pub fn pack(form: &str, b: &[u8]) -> Vec<u8> {
    match form {
        "deflate" => deflate::compress_to_vec_zlib(b, 6),
        "deflate-raw" => deflate::compress_to_vec(b, 6),
        _ => {
            let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
            out.extend(deflate::compress_to_vec(b, 6));
            out.extend(sum(b).to_le_bytes());
            out.extend((b.len() as u32).to_le_bytes());
            out
        }
    }
}

/// Nada si no es lo que dice ser o está estropeado.
pub fn unpack(form: &str, b: &[u8]) -> Option<Vec<u8>> {
    match form {
        "deflate" => inflate::decompress_to_vec_zlib_with_limit(b, MOST).ok(),
        "deflate-raw" => inflate::decompress_to_vec_with_limit(b, MOST).ok(),
        _ => {
            if b.len() < 18 || b[..3] != [0x1f, 0x8b, 8] { return None }
            let (flags, mut at) = (b[3], 10);
            if flags & 4 != 0 { at += 2 + u16::from_le_bytes([*b.get(at)?, *b.get(at + 1)?]) as usize }
            for bit in [8, 16] { if flags & bit != 0 { at += b.get(at..)?.iter().position(|c| *c == 0)? + 1 } }
            if flags & 2 != 0 { at += 2 }
            let end = b.len() - 8;
            let out = inflate::decompress_to_vec_with_limit(b.get(at..end)?, MOST).ok()?;
            let word = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
            (word(end) == sum(&out) && word(end + 4) == out.len() as u32).then_some(out)
        }
    }
}
