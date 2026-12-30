//! Canonical binary and Base32 encodings shared across cryptographic primitives.

use crate::{Error, Result};

/// A label and its fields, each preceded by its length as a big-endian `u64`.
pub(crate) fn field_list(label: &str, fields: &[&[u8]]) -> Vec<u8> {
    let size = 8 + label.len() + fields.iter().map(|f| 8 + f.len()).sum::<usize>();
    let mut out = Vec::with_capacity(size);
    for field in std::iter::once(&label.as_bytes()).chain(fields) {
        out.extend((field.len() as u64).to_be_bytes());
        out.extend(*field);
    }
    out
}

/// Reads a fixed layout front to back, failing on short input.
pub(crate) struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self(bytes)
    }

    pub fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(len).ok_or(Error::Malformed)?;
        self.0 = tail;
        Ok(head)
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("take returns N bytes"))
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub fn u16(&mut self) -> Result<u16> {
        self.array().map(u16::from_be_bytes)
    }

    pub fn u32(&mut self) -> Result<u32> {
        self.array().map(u32::from_be_bytes)
    }

    pub fn i64(&mut self) -> Result<i64> {
        self.array().map(i64::from_be_bytes)
    }

    /// Fails unless the next byte matches the expected format version.
    pub fn version(&mut self, expected: u8) -> Result<()> {
        match self.u8()? {
            v if v == expected => Ok(()),
            other => Err(Error::UnsupportedVersion(other)),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn rest(self) -> &'a [u8] {
        self.0
    }

    pub fn finish(self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Error::Malformed)
        }
    }
}

pub(crate) fn utf8(bytes: &[u8]) -> Result<String> {
    String::from_utf8(bytes.to_vec()).map_err(|_| Error::Malformed)
}

/// Crockford's Base32 alphabet. It leaves out I, L, O and U so that nothing written down
/// can be mistaken for a digit.
const BASE32: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Crockford Base32, most significant bit first, with zero bits filling the last character.
pub(crate) fn base32_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity((bytes.len() * 8).div_ceil(5));
    let (mut buffer, mut bits) = (0u32, 0);
    for byte in bytes {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(BASE32[(buffer >> bits) as usize & 31]));
        }
        buffer &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(char::from(BASE32[(buffer << (5 - bits)) as usize & 31]));
    }
    out
}

/// The value of one character, reading the look-alikes I and L as 1 and O as 0.
pub(crate) fn base32_value(character: char) -> Option<u8> {
    let upper = match character.to_ascii_uppercase() {
        'I' | 'L' => '1',
        'O' => '0',
        other => other,
    };
    BASE32
        .iter()
        .position(|symbol| char::from(*symbol) == upper)
        .map(|index| index as u8)
}

/// Decodes [`base32_encode`] output. Trailing padding bits must be zero so every byte slice
/// has a single canonical text representation.
pub(crate) fn base32_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 5 / 8);
    let (mut buffer, mut bits) = (0u32, 0);
    for character in text.chars() {
        buffer = (buffer << 5) | u32::from(base32_value(character)?);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    (bits < 5 && buffer == 0).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_lists_with_moved_boundaries_differ() {
        assert_ne!(
            field_list("l", &[b"ab", b"c"]),
            field_list("l", &[b"a", b"bc"])
        );
        assert_ne!(field_list("la", &[b"b"]), field_list("l", &[b"ab"]));
        assert_ne!(field_list("l", &[b"a", b""]), field_list("l", &[b"a"]));
    }

    #[test]
    fn base32_round_trips_every_length() {
        for len in 0..40u8 {
            let bytes: Vec<u8> = (0..len).map(|i| i.wrapping_mul(37) ^ 0xa5).collect();
            assert_eq!(base32_decode(&base32_encode(&bytes)), Some(bytes));
        }
    }

    #[test]
    fn base32_rejects_nonzero_leftover_bits_and_spare_characters() {
        assert_eq!(base32_encode(&[0xff]), "ZW");
        assert_eq!(base32_decode("ZZ"), None);
        assert_eq!(base32_decode("ZW0"), None);
        assert_eq!(base32_decode("U0"), None);
    }
}
