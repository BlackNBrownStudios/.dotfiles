//! SHA-1 (FIPS 180-4), hand-written because the crate takes no dependency: a shaping item's
//! `shape_sig:` is the first 12 hex digits of `sha1sum` over how its row read, and the queue's items
//! already hold those digits, so the port must hash byte for byte as the shell did.

const H0: [u32; 5] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0];

fn block(h: &mut [u32; 5], b: &[u8; 64]) {
    let mut w = [0u32; 80];
    for (i, c) in b.as_chunks::<4>().0.iter().enumerate() {
        w[i] = u32::from_be_bytes(*c);
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }
    let [mut a, mut bb, mut c, mut d, mut e] = *h;
    for (i, wi) in w.iter().enumerate() {
        let (f, k) = match i {
            0..20 => ((bb & c) | (!bb & d), 0x5a827999),
            20..40 => (bb ^ c ^ d, 0x6ed9eba1),
            40..60 => ((bb & c) | (bb & d) | (c & d), 0x8f1bbcdc),
            _ => (bb ^ c ^ d, 0xca62c1d6),
        };
        let t = a
            .rotate_left(5)
            .wrapping_add(f)
            .wrapping_add(e)
            .wrapping_add(k)
            .wrapping_add(*wi);
        e = d;
        d = c;
        c = bb.rotate_left(30);
        bb = a;
        a = t;
    }
    for (x, y) in h.iter_mut().zip([a, bb, c, d, e]) {
        *x = x.wrapping_add(y);
    }
}

/// The digest of `data` as `sha1sum` prints it: 40 lowercase hex digits.
pub fn hex(data: &[u8]) -> String {
    let mut h = H0;
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_be_bytes());
    for b in msg.as_chunks::<64>().0 {
        block(&mut h, b);
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digests_match_sha1sum() {
        assert_eq!(hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        // two blocks: the padding spills past the first
        assert_eq!(
            hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
    }
}
