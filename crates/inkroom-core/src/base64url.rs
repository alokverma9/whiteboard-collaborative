//! Minimal URL-safe Base64 (RFC 4648 §5, unpadded) encoding and decoding.

use thiserror::Error;

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Error returned when decoding an invalid `Base64URL` string.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid base64url input")]
pub struct Base64UrlError;

/// Encode bytes using unpadded URL-safe Base64 (`[A-Za-z0-9_-]`).
pub fn encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[((triple >> 18) & 0x3f) as usize] as char);
        out.push(ALPHABET[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[((triple >> 6) & 0x3f) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(triple & 0x3f) as usize] as char);
        }
    }
    out
}

const fn decode_char(byte: u8) -> Result<u8, Base64UrlError> {
    match byte {
        b'A'..=b'Z' => Ok(byte - b'A'),
        b'a'..=b'z' => Ok(byte - b'a' + 26),
        b'0'..=b'9' => Ok(byte - b'0' + 52),
        b'-' => Ok(62),
        b'_' => Ok(63),
        _ => Err(Base64UrlError),
    }
}

/// Decode an unpadded URL-safe Base64 string, rejecting padding or non-canonical trailing bits.
pub fn decode(input: &str) -> Result<Vec<u8>, Base64UrlError> {
    let bytes = input.as_bytes();
    if bytes.len() % 4 == 1 {
        return Err(Base64UrlError);
    }

    let mut out = Vec::with_capacity((bytes.len() / 4) * 3 + 2);
    for chunk in bytes.chunks(4) {
        match chunk {
            [c0, c1, c2, c3] => {
                let v0 = u32::from(decode_char(*c0)?);
                let v1 = u32::from(decode_char(*c1)?);
                let v2 = u32::from(decode_char(*c2)?);
                let v3 = u32::from(decode_char(*c3)?);
                let triple = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
                out.push(((triple >> 16) & 0xff) as u8);
                out.push(((triple >> 8) & 0xff) as u8);
                out.push((triple & 0xff) as u8);
            }
            [c0, c1, c2] => {
                let v0 = u32::from(decode_char(*c0)?);
                let v1 = u32::from(decode_char(*c1)?);
                let v2 = u32::from(decode_char(*c2)?);
                if (v2 & 0x03) != 0 {
                    return Err(Base64UrlError);
                }
                let triple = (v0 << 18) | (v1 << 12) | (v2 << 6);
                out.push(((triple >> 16) & 0xff) as u8);
                out.push(((triple >> 8) & 0xff) as u8);
            }
            [c0, c1] => {
                let v0 = u32::from(decode_char(*c0)?);
                let v1 = u32::from(decode_char(*c1)?);
                if (v1 & 0x0f) != 0 {
                    return Err(Base64UrlError);
                }
                let triple = (v0 << 18) | (v1 << 12);
                out.push(((triple >> 16) & 0xff) as u8);
            }
            _ => return Err(Base64UrlError),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_roundtrips_arbitrary_lengths() {
        for len in 0..=64 {
            let input: Vec<u8> = (0..len)
                .map(|i| u8::try_from(i * 7 % 256).unwrap())
                .collect();
            let encoded = encode(&input);
            assert!(!encoded.contains('='));
            let decoded = decode(&encoded).unwrap();
            assert_eq!(decoded, input);
        }
        assert!(decode("a").is_err());
        assert!(decode("ab=").is_err());
        assert!(decode("ab+d").is_err());
    }
}
