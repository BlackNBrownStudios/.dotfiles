//! base64, RFC 4648: the standard alphabet with padding as `base64` prints it, the url alphabet with no
//! padding as JOSE writes each part, and `base64 -d`. The one copy: agent-hold's `under:` line, the
//! App Store Connect key and gh-app's JWT read it.

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Each 3-byte chunk as its 2 to 4 alphabet bytes, `map` applied to each.
fn chars(b: &[u8], map: impl Fn(u8) -> char) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for chunk in b.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |a, (i, x)| a | (*x as u32) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(map(B64[(n >> (18 - 6 * i) & 63) as usize]));
        }
    }
    out
}

/// `base64 | tr -d '\n'`: the standard alphabet, padded to a multiple of 4.
pub fn encode(b: &[u8]) -> String {
    let mut out = chars(b, char::from);
    while out.len() % 4 != 0 {
        out.push('=');
    }
    out
}

/// base64url with no padding, as JOSE writes each part.
pub fn encode_url(b: &[u8]) -> String {
    chars(b, |c| match c {
        b'+' => '-',
        b'/' => '_',
        c => c as char,
    })
}

/// `base64 -d`: whitespace skipped, padding optional; None for any other byte off the alphabet.
pub fn decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace()) {
        if c == b'=' {
            break;
        }
        let v = B64.iter().position(|b| *b == c)? as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_pads_as_base64_prints_it() {
        assert_eq!(encode(b""), "");
        assert_eq!(encode(b"f"), "Zg==");
        assert_eq!(encode(b"fo"), "Zm8=");
        assert_eq!(encode(b"foo"), "Zm9v");
        assert_eq!(encode(&[0xfb, 0xff]), "+/8=");
        assert_eq!(
            decode(&encode(b"resource: x\nby: y\n")).unwrap(),
            b"resource: x\nby: y\n"
        );
    }

    #[test]
    fn encode_url_has_no_padding_and_the_url_alphabet() {
        assert_eq!(encode_url(b""), "");
        assert_eq!(encode_url(b"f"), "Zg");
        assert_eq!(encode_url(b"fo"), "Zm8");
        assert_eq!(encode_url(b"foo"), "Zm9v");
        assert_eq!(encode_url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn decode_skips_whitespace_and_refuses_other_bytes() {
        assert_eq!(decode("Zm9v\nYmFy").unwrap(), b"foobar");
        assert_eq!(decode("Zg==").unwrap(), b"f");
        // NEGATIVE CONTROL: a byte off the alphabet is no base64
        assert!(decode("Zm9v!").is_none());
    }
}
