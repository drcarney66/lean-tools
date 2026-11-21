//! Zero-dependency base64 encoder for raw bytes and little-endian `u32` tables.

const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn encode_bytes(input: &[u8]) -> String {
  let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
  for chunk in input.chunks(3) {
    let b0 = u32::from(chunk[0]);
    let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
    let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
    let n = (b0 << 16) | (b1 << 8) | b2;
    out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
    out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
    out.push(if chunk.len() > 1 {
      TABLE[((n >> 6) & 0x3F) as usize] as char
    } else {
      '='
    });
    out.push(if chunk.len() > 2 {
      TABLE[(n & 0x3F) as usize] as char
    } else {
      '='
    });
  }
  out
}

pub fn encode_u32_le(words: &[u32]) -> String {
  let mut bytes = Vec::with_capacity(words.len() * 4);
  for &w in words {
    bytes.extend_from_slice(&w.to_le_bytes());
  }
  encode_bytes(&bytes)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn rfc4648_vectors() {
    assert_eq!(encode_bytes(b""), "");
    assert_eq!(encode_bytes(b"f"), "Zg==");
    assert_eq!(encode_bytes(b"fo"), "Zm8=");
    assert_eq!(encode_bytes(b"foo"), "Zm9v");
    assert_eq!(encode_bytes(b"foob"), "Zm9vYg==");
    assert_eq!(encode_bytes(b"fooba"), "Zm9vYmE=");
    assert_eq!(encode_bytes(b"foobar"), "Zm9vYmFy");
  }

  #[test]
  fn u32_le_encoding() {
    let b64 = encode_u32_le(&[0x0403_0201, 0x0807_0605]);
    assert_eq!(b64, encode_bytes(&[1, 2, 3, 4, 5, 6, 7, 8]));
  }
}
