//! SHA-256 as in FIPS 180-4. Checked against `sha256sum` in tests/shim.sh.

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, //
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, //
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, //
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, //
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, //
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, //
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, //
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub struct Sha256 {
    h: [u32; 8],
    buf: [u8; 64],
    len: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub fn new() -> Self {
        let h = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
        Sha256 { h, buf: [0; 64], len: 0 }
    }

    pub fn add(&mut self, mut data: &[u8]) {
        let used = (self.len % 64) as usize;
        self.len += data.len() as u64;
        if used > 0 {
            let n = data.len().min(64 - used);
            self.buf[used..used + n].copy_from_slice(&data[..n]);
            data = &data[n..];
            if used + n < 64 {
                return;
            }
            let block = self.buf;
            blocks(&mut self.h, &block);
        }
        let whole = data.len() / 64 * 64;
        blocks(&mut self.h, &data[..whole]);
        self.buf[..data.len() - whole].copy_from_slice(&data[whole..]);
    }

    pub fn hex(mut self) -> String {
        let bits = self.len * 8;
        let used = (self.len % 64) as usize;
        let mut end = [0u8; 72];
        end[0] = 0x80;
        let n = if used < 56 { 56 - used } else { 120 - used };
        end[n..n + 8].copy_from_slice(&bits.to_be_bytes());
        self.add(&end[..n + 8]);
        self.h.iter().map(|x| format!("{x:08x}")).collect()
    }
}

pub fn hex_of(data: &[u8]) -> String {
    let mut s = Sha256::new();
    s.add(data);
    s.hex()
}

/// `data` has whole blocks of 64 bytes.
fn blocks(h: &mut [u32; 8], data: &[u8]) {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("sha") && is_x86_feature_detected!("sse4.1") && is_x86_feature_detected!("ssse3") {
        // SAFETY: the processor has these instructions.
        return unsafe { with_sha_ni(h, data) };
    }
    for block in data.chunks_exact(64) {
        plain(h, block);
    }
}

fn plain(h: &mut [u32; 8], block: &[u8]) {
    let mut w = [0u32; 64];
    for (x, b) in w.iter_mut().zip(block.chunks_exact(4)) {
        *x = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    }
    for i in 16..64 {
        let (a, b) = (w[i - 15], w[i - 2]);
        w[i] = w[i - 16]
            .wrapping_add(w[i - 7])
            .wrapping_add(a.rotate_right(7) ^ a.rotate_right(18) ^ a >> 3)
            .wrapping_add(b.rotate_right(17) ^ b.rotate_right(19) ^ b >> 10);
    }
    let mut v = *h;
    for i in 0..64 {
        let t1 = v[7]
            .wrapping_add(v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25))
            .wrapping_add((v[4] & v[5]) ^ (!v[4] & v[6]))
            .wrapping_add(K[i])
            .wrapping_add(w[i]);
        let t2 = (v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22))
            .wrapping_add((v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]));
        v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
    }
    for (x, y) in h.iter_mut().zip(v) {
        *x = x.wrapping_add(y);
    }
}

/// The same with the processor's own instructions, which most of them have since about 2019.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sha,sse2,ssse3,sse4.1")]
unsafe fn with_sha_ni(h: &mut [u32; 8], data: &[u8]) {
    use std::arch::x86_64::*;
    // SAFETY: the caller checked for the instructions. Everything is read from and written
    // to whole arrays, or blocks of 64 bytes from chunks_exact, without need of alignment.
    unsafe {
        let order = _mm_set_epi64x(0x0c0d0e0f08090a0b, 0x0405060700010203);
        // They want the state as ABEF and CDGH.
        let abcd = _mm_shuffle_epi32(_mm_loadu_si128(h.as_ptr().cast()), 0xb1);
        let efgh = _mm_shuffle_epi32(_mm_loadu_si128(h.as_ptr().add(4).cast()), 0x1b);
        let mut abef = _mm_alignr_epi8(abcd, efgh, 8);
        let mut cdgh = _mm_blend_epi16(efgh, abcd, 0xf0);
        for block in data.chunks_exact(64) {
            let (abef0, cdgh0) = (abef, cdgh);
            let mut w = [_mm_setzero_si128(); 4];
            for (i, x) in w.iter_mut().enumerate() {
                *x = _mm_shuffle_epi8(_mm_loadu_si128(block.as_ptr().add(16 * i).cast()), order);
            }
            for i in 0..16 {
                if i >= 4 {
                    // w[i % 4] has the words from 16 rounds ago.
                    let mixed = _mm_add_epi32(_mm_sha256msg1_epu32(w[i % 4], w[(i + 1) % 4]), _mm_alignr_epi8(w[(i + 3) % 4], w[(i + 2) % 4], 4));
                    w[i % 4] = _mm_sha256msg2_epu32(mixed, w[(i + 3) % 4]);
                }
                let k = _mm_add_epi32(w[i % 4], _mm_loadu_si128(K.as_ptr().add(4 * i).cast()));
                cdgh = _mm_sha256rnds2_epu32(cdgh, abef, k);
                abef = _mm_sha256rnds2_epu32(abef, cdgh, _mm_shuffle_epi32(k, 0x0e));
            }
            abef = _mm_add_epi32(abef, abef0);
            cdgh = _mm_add_epi32(cdgh, cdgh0);
        }
        let feba = _mm_shuffle_epi32(abef, 0x1b);
        let dchg = _mm_shuffle_epi32(cdgh, 0xb1);
        _mm_storeu_si128(h.as_mut_ptr().cast(), _mm_blend_epi16(feba, dchg, 0xf0));
        _mm_storeu_si128(h.as_mut_ptr().add(4).cast(), _mm_alignr_epi8(dchg, feba, 8));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_sums() {
        assert_eq!(hex_of(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex_of(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn both_ways_and_any_pieces_give_the_same() {
        let data: Vec<u8> = (0..1000u32).map(|i| (i * 7 + i / 13) as u8).collect();
        for n in 0..300 {
            let mut h = Sha256::new().h;
            let mut padded = data[..n].to_vec();
            padded.push(0x80);
            while padded.len() % 64 != 56 {
                padded.push(0);
            }
            padded.extend((n as u64 * 8).to_be_bytes());
            padded.chunks_exact(64).for_each(|b| plain(&mut h, b));
            let expected: String = h.iter().map(|x| format!("{x:08x}")).collect();
            assert_eq!(hex_of(&data[..n]), expected);
            let mut s = Sha256::new();
            data[..n].chunks(1 + n % 70).for_each(|p| s.add(p));
            assert_eq!(s.hex(), expected);
        }
    }
}
