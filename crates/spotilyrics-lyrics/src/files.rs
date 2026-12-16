//! Local and network lyrics share the same bounded decoding path.
use crate::{Error, MAX_BYTES, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use encoding_rs::{GB18030, UTF_16BE, UTF_16LE};
use flate2::read::ZlibDecoder;
use std::io::Read;

pub fn decode(input: &[u8]) -> Result<String> {
    if input.len() > MAX_BYTES {
        return Err(Error::TooLarge);
    }
    if input.starts_with(b"krc1") {
        return krc(input);
    }
    let encoding = match input.get(..2) {
        Some([0xff, 0xfe]) => UTF_16LE,
        Some([0xfe, 0xff]) => UTF_16BE,
        _ => match std::str::from_utf8(input) {
            Ok(s) => return Ok(s.trim_start_matches('\u{feff}').to_owned()),
            Err(_) => GB18030,
        },
    };
    let (s, _, bad) = encoding.decode(input);
    if bad {
        return Err(Error::Format);
    }
    if s.len() > MAX_BYTES {
        return Err(Error::TooLarge);
    }
    Ok(s.into_owned())
}
fn unzip(data: &[u8]) -> Result<String> {
    let mut s = String::new();
    ZlibDecoder::new(data)
        .take(MAX_BYTES as u64 + 1)
        .read_to_string(&mut s)
        .map_err(|_| Error::Format)?;
    if s.len() > MAX_BYTES {
        return Err(Error::TooLarge);
    }
    Ok(s.trim_start_matches('\u{feff}').to_owned())
}
pub fn from_base64(raw: &str) -> Result<Vec<u8>> {
    if raw.len() > MAX_BYTES * 2 {
        return Err(Error::TooLarge);
    }
    STANDARD.decode(raw.trim()).map_err(|_| Error::Format)
}
pub fn krc(raw: &[u8]) -> Result<String> {
    // Adapted from the KRC container codec by WXRIW, revision 3fc579b (Apache-2.0).
    const K: [u8; 16] = [
        0x40, 0x47, 0x61, 0x77, 0x5e, 0x32, 0x74, 0x47, 0x51, 0x36, 0x31, 0x2d, 0xce, 0xd2, 0x6e,
        0x69,
    ];
    let packed = raw.strip_prefix(b"krc1").ok_or(Error::Format)?;
    if packed.len() > MAX_BYTES {
        return Err(Error::TooLarge);
    }
    let data: Vec<_> = packed
        .iter()
        .zip(K.iter().cycle())
        .map(|(a, b)| a ^ b)
        .collect();
    unzip(&data)
}
pub fn qrc(raw: &str) -> Result<String> {
    if raw.len() > MAX_BYTES * 2 {
        return Err(Error::TooLarge);
    }
    if raw.trim_start().starts_with('[') {
        return Ok(raw.trim().to_owned());
    }
    let mut bytes = hex::decode(raw.trim()).map_err(|_| Error::Format)?;
    if bytes.is_empty() || bytes.len() % 8 != 0 {
        return Err(Error::Format);
    }
    crate::qrc::unpack(&mut bytes);
    let text = unzip(&bytes)?;
    if text.trim_start().starts_with('<') {
        // XML attribute normalization normally replaces every LF with a space.
        // QRC uses those LFs for line breaks; keep them as character entities.
        let text = text.replace('\r', "").replace('\n', "&#10;");
        let start = text.find("<Lyric_1").ok_or(Error::Format)?;
        let end = text[start..].find("/>").ok_or(Error::Format)? + start + 2;
        let doc = roxmltree::Document::parse(&text[start..end]).map_err(|_| Error::Format)?;
        return doc
            .root_element()
            .attribute("LyricContent")
            .map(str::to_owned)
            .ok_or(Error::Format);
    }
    Ok(text)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_encodings() {
        assert_eq!(decode(b"\xff\xfe\x41\x00").unwrap(), "A");
        assert_eq!(decode(b"\xfe\xff\x6d\x77").unwrap(), "海");
        assert_eq!(decode(b"\xba\xa3").unwrap(), "海");
        assert_eq!(decode(b"\xef\xbb\xbfhello").unwrap(), "hello");
        assert!(qrc("FF00").is_err());
        assert!(krc(b"krc1abcd").is_err());
    }
}
