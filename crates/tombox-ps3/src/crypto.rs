//! Block ciphers used by the PS3 disc and RAGE layers (zero dependencies).
//!
//! * AES-128 (FIPS-197) with CBC mode for PS3 Blu-ray disc sectors:
//!   each encrypted 2048-byte sector is decrypted independently with the
//!   16-byte per-disc key and IV = 12 zero bytes || big-endian sector number.
//! * AES-128-CTR for encrypted PS3 SELF metadata and segment payloads:
//!   the 128-bit counter starts at the IV and increments big-endian after
//!   every block (as in libtomcrypt `aes_crypt_ctr`).
//! * AES-256-CBC for the 64-byte SELF metadata-info block (encrypted with
//!   the loader's 32-byte ERK and 16-byte RIV).
//! * AES-256 (FIPS-197) with the GTA IV RAGE block cipher for encrypted RPF
//!   tables of contents: every 16-byte block is decrypted 16 times in a row
//!   with AES-256-ECB (single block, no IV, no chaining); a final partial
//!   block is left untouched.
//!
//! The AES implementation is the straightforward byte-oriented FIPS-197
//! algorithm (SubBytes, ShiftRows, MixColumns, AddRoundKey and inverses).
//! Speed is not a goal; correctness is checked against the FIPS-197 and
//! NIST SP 800-38A test vectors below.

/// One AES block.
pub type Block = [u8; 16];

const fn xtime(a: u8) -> u8 {
    (a << 1) ^ if a & 0x80 != 0 { 0x1b } else { 0 }
}

const fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    let mut i = 0;
    while i < 8 {
        if b & 1 != 0 {
            p ^= a;
        }
        a = xtime(a);
        b >>= 1;
        i += 1;
    }
    p
}

const fn gf_inv(a: u8) -> u8 {
    // a^254 = a^-1 in GF(2^8); 0 maps to 0.
    if a == 0 {
        return 0;
    }
    let mut result = 1u8;
    let mut base = a;
    let mut e = 254u8;
    while e > 0 {
        if e & 1 != 0 {
            result = gf_mul(result, base);
        }
        base = gf_mul(base, base);
        e >>= 1;
    }
    result
}

const fn make_sbox() -> [u8; 256] {
    let mut s = [0u8; 256];
    let mut x = 0usize;
    while x < 256 {
        let inv = gf_inv(x as u8);
        s[x] = inv
            ^ ((inv << 1) | (inv >> 7))
            ^ ((inv << 2) | (inv >> 6))
            ^ ((inv << 3) | (inv >> 5))
            ^ ((inv << 4) | (inv >> 4))
            ^ 0x63;
        x += 1;
    }
    s
}

const fn make_inv_sbox(sbox: &[u8; 256]) -> [u8; 256] {
    let mut inv = [0u8; 256];
    let mut x = 0usize;
    while x < 256 {
        inv[sbox[x] as usize] = x as u8;
        x += 1;
    }
    inv
}

const SBOX: [u8; 256] = make_sbox();
const INV_SBOX: [u8; 256] = make_inv_sbox(&SBOX);
const RCON: [u8; 10] = [
    0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36,
];

/// AES block cipher with an expanded key (128- or 256-bit).
#[derive(Clone)]
struct Aes {
    rounds: usize,
    /// Expanded round keys: `(rounds + 1) * 16` bytes.
    rk: Vec<u8>,
}

impl Aes {
    fn new(key: &[u8]) -> Self {
        let nk = key.len() / 4;
        assert!(nk == 4 || nk == 8, "AES key must be 16 or 32 bytes");
        let rounds = nk + 6;
        let words = 4 * (rounds + 1);
        let mut w = vec![0u8; words * 4];
        w[..key.len()].copy_from_slice(key);
        for i in nk..words {
            let mut t = [w[(i - 1) * 4], w[(i - 1) * 4 + 1], w[(i - 1) * 4 + 2], w[(i - 1) * 4 + 3]];
            if i % nk == 0 {
                t = [t[1], t[2], t[3], t[0]];
                for b in &mut t {
                    *b = SBOX[*b as usize];
                }
                t[0] ^= RCON[i / nk - 1];
            } else if nk > 6 && i % nk == 4 {
                for b in &mut t {
                    *b = SBOX[*b as usize];
                }
            }
            for j in 0..4 {
                w[i * 4 + j] = w[(i - nk) * 4 + j] ^ t[j];
            }
        }
        Aes { rounds, rk: w }
    }

    fn add_round_key(&self, state: &mut Block, round: usize) {
        let rk = &self.rk[round * 16..round * 16 + 16];
        for i in 0..16 {
            state[i] ^= rk[i];
        }
    }

    fn encrypt_block(&self, state: &mut Block) {
        self.add_round_key(state, 0);
        for round in 1..self.rounds {
            sub_bytes(state);
            shift_rows(state);
            mix_columns(state);
            self.add_round_key(state, round);
        }
        sub_bytes(state);
        shift_rows(state);
        self.add_round_key(state, self.rounds);
    }

    fn decrypt_block(&self, state: &mut Block) {
        self.add_round_key(state, self.rounds);
        for round in (1..self.rounds).rev() {
            inv_shift_rows(state);
            inv_sub_bytes(state);
            self.add_round_key(state, round);
            inv_mix_columns(state);
        }
        inv_shift_rows(state);
        inv_sub_bytes(state);
        self.add_round_key(state, 0);
    }
}

fn sub_bytes(s: &mut Block) {
    for b in s.iter_mut() {
        *b = SBOX[*b as usize];
    }
}

fn inv_sub_bytes(s: &mut Block) {
    for b in s.iter_mut() {
        *b = INV_SBOX[*b as usize];
    }
}

/// Row `r` shifts left by `r` columns; the state is column-major
/// (`index = 4 * column + row`).
fn shift_rows(s: &mut Block) {
    let old = *s;
    for r in 1..4 {
        for c in 0..4 {
            s[4 * c + r] = old[4 * ((c + r) % 4) + r];
        }
    }
}

fn inv_shift_rows(s: &mut Block) {
    let old = *s;
    for r in 1..4 {
        for c in 0..4 {
            s[4 * c + r] = old[4 * ((c + 4 - r) % 4) + r];
        }
    }
}

fn mix_columns(s: &mut Block) {
    for c in 0..4 {
        let i = 4 * c;
        let (a0, a1, a2, a3) = (s[i], s[i + 1], s[i + 2], s[i + 3]);
        s[i] = xtime(a0) ^ (xtime(a1) ^ a1) ^ a2 ^ a3;
        s[i + 1] = a0 ^ xtime(a1) ^ (xtime(a2) ^ a2) ^ a3;
        s[i + 2] = a0 ^ a1 ^ xtime(a2) ^ (xtime(a3) ^ a3);
        s[i + 3] = (xtime(a0) ^ a0) ^ a1 ^ a2 ^ xtime(a3);
    }
}

fn inv_mix_columns(s: &mut Block) {
    for c in 0..4 {
        let i = 4 * c;
        let (a0, a1, a2, a3) = (s[i], s[i + 1], s[i + 2], s[i + 3]);
        let m = |a: u8, x: u8| gf_mul(a, x);
        s[i] = m(a0, 14) ^ m(a1, 11) ^ m(a2, 13) ^ m(a3, 9);
        s[i + 1] = m(a0, 9) ^ m(a1, 14) ^ m(a2, 11) ^ m(a3, 13);
        s[i + 2] = m(a0, 13) ^ m(a1, 9) ^ m(a2, 14) ^ m(a3, 11);
        s[i + 3] = m(a0, 11) ^ m(a1, 13) ^ m(a2, 9) ^ m(a3, 14);
    }
}

fn cbc_encrypt(aes: &Aes, iv: &Block, data: &mut [u8]) {
    assert!(data.len() % 16 == 0, "CBC data must be a multiple of 16 bytes");
    let mut prev = *iv;
    for chunk in data.chunks_exact_mut(16) {
        let mut b: Block = chunk.try_into().unwrap();
        for i in 0..16 {
            b[i] ^= prev[i];
        }
        aes.encrypt_block(&mut b);
        chunk.copy_from_slice(&b);
        prev = b;
    }
}

fn cbc_decrypt(aes: &Aes, iv: &Block, data: &mut [u8]) {
    assert!(data.len() % 16 == 0, "CBC data must be a multiple of 16 bytes");
    let mut prev = *iv;
    for chunk in data.chunks_exact_mut(16) {
        let cipher: Block = chunk.try_into().unwrap();
        let mut b = cipher;
        aes.decrypt_block(&mut b);
        for i in 0..16 {
            b[i] ^= prev[i];
        }
        chunk.copy_from_slice(&b);
        prev = cipher;
    }
}

/// AES-128 block cipher, CBC mode and CTR mode.
#[derive(Clone)]
pub struct Aes128(Aes);

impl Aes128 {
    pub fn new(key: &[u8; 16]) -> Self {
        Aes128(Aes::new(key))
    }

    pub fn encrypt_block(&self, block: &mut Block) {
        self.0.encrypt_block(block);
    }

    pub fn decrypt_block(&self, block: &mut Block) {
        self.0.decrypt_block(block);
    }

    /// CBC encryption in place; `data.len()` must be a multiple of 16.
    pub fn encrypt_cbc(&self, iv: &Block, data: &mut [u8]) {
        cbc_encrypt(&self.0, iv, data);
    }

    /// CBC decryption in place; `data.len()` must be a multiple of 16.
    pub fn decrypt_cbc(&self, iv: &Block, data: &mut [u8]) {
        cbc_decrypt(&self.0, iv, data);
    }

    /// AES-128-CTR in place: XOR `data` with the AES encryption of the
    /// counter block, starting at `iv` and incrementing the 128-bit counter
    /// big-endian after each block. A trailing partial block is handled.
    pub fn ctr_apply(&self, iv: &Block, data: &mut [u8]) {
        let mut counter = *iv;
        for chunk in data.chunks_mut(16) {
            let mut keystream = counter;
            self.0.encrypt_block(&mut keystream);
            for (byte, key_byte) in chunk.iter_mut().zip(keystream.iter()) {
                *byte ^= *key_byte;
            }
            for i in (0..16).rev() {
                counter[i] = counter[i].wrapping_add(1);
                if counter[i] != 0 {
                    break;
                }
            }
        }
    }
}

/// AES-256 block cipher, CBC mode and the GTA IV RAGE block cipher.
pub struct Aes256(Aes);

impl Aes256 {
    pub fn new(key: &[u8; 32]) -> Self {
        Aes256(Aes::new(key))
    }

    pub fn encrypt_block(&self, block: &mut Block) {
        self.0.encrypt_block(block);
    }

    pub fn decrypt_block(&self, block: &mut Block) {
        self.0.decrypt_block(block);
    }

    /// CBC encryption in place; `data.len()` must be a multiple of 16.
    pub fn encrypt_cbc(&self, iv: &Block, data: &mut [u8]) {
        cbc_encrypt(&self.0, iv, data);
    }

    /// CBC decryption in place; `data.len()` must be a multiple of 16.
    pub fn decrypt_cbc(&self, iv: &Block, data: &mut [u8]) {
        cbc_decrypt(&self.0, iv, data);
    }
}

/// Number of chained AES-256 block operations per 16-byte block in the
/// GTA IV RAGE cipher (RPF tables of contents, IMG and SCO data).
pub const RAGE_ROUNDS: usize = 16;

/// GTA IV RAGE decryption in place: each full 16-byte block is decrypted 16
/// times with AES-256-ECB. A trailing partial block is left untouched.
pub fn rage_decrypt(data: &mut [u8], key: &[u8; 32]) {
    let aes = Aes256::new(key);
    for chunk in data.chunks_exact_mut(16) {
        let mut block: Block = chunk.try_into().unwrap();
        for _ in 0..RAGE_ROUNDS {
            aes.decrypt_block(&mut block);
        }
        chunk.copy_from_slice(&block);
    }
}

/// GTA IV RAGE encryption in place (inverse of [`rage_decrypt`]): each full
/// 16-byte block is encrypted 16 times with AES-256-ECB.
pub fn rage_encrypt(data: &mut [u8], key: &[u8; 32]) {
    let aes = Aes256::new(key);
    for chunk in data.chunks_exact_mut(16) {
        let mut block: Block = chunk.try_into().unwrap();
        for _ in 0..RAGE_ROUNDS {
            aes.encrypt_block(&mut block);
        }
        chunk.copy_from_slice(&block);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(clean.len() % 2 == 0);
        (0..clean.len() / 2)
            .map(|i| u8::from_str_radix(&clean[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }

    fn block(s: &str) -> Block {
        hex(s).try_into().unwrap()
    }

    #[test]
    fn aes128_matches_fips_197_vector() {
        let key: [u8; 16] = hex("000102030405060708090a0b0c0d0e0f").try_into().unwrap();
        let aes = Aes128::new(&key);
        let mut b = block("00112233445566778899aabbccddeeff");
        aes.encrypt_block(&mut b);
        assert_eq!(b, block("69c4e0d86a7b0430d8cdb78070b4c55a"));
        aes.decrypt_block(&mut b);
        assert_eq!(b, block("00112233445566778899aabbccddeeff"));
    }

    #[test]
    fn aes256_matches_fips_197_vector() {
        let key: [u8; 32] = hex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f")
            .try_into()
            .unwrap();
        let aes = Aes256::new(&key);
        let mut b = block("00112233445566778899aabbccddeeff");
        aes.encrypt_block(&mut b);
        assert_eq!(b, block("8ea2b7ca516745bfeafc49904b496089"));
        aes.decrypt_block(&mut b);
        assert_eq!(b, block("00112233445566778899aabbccddeeff"));
    }

    #[test]
    fn aes128_cbc_matches_nist_sp_800_38a() {
        // F.2.1 CBC-AES128.Encrypt / F.2.2 CBC-AES128.Decrypt (first 3 blocks).
        let key: [u8; 16] = hex("2b7e151628aed2a6abf7158809cf4f3c").try_into().unwrap();
        let iv = block("000102030405060708090a0b0c0d0e0f");
        let plain = hex(
            "6bc1bee22e409f96e93d7e117393172a\
             ae2d8a571e03ac9c9eb76fac45af8e51\
             30c81c46a35ce411e5fbc1191a0a52ef",
        );
        let cipher = hex(
            "7649abac8119b246cee98e9b12e9197d\
             5086cb9b507219ee95db113a917678b2\
             73bed6b8e3c1743b7116e69e22229516",
        );
        let aes = Aes128::new(&key);
        let mut data = plain.clone();
        aes.encrypt_cbc(&iv, &mut data);
        assert_eq!(data, cipher);
        aes.decrypt_cbc(&iv, &mut data);
        assert_eq!(data, plain);
    }

    #[test]
    fn aes128_ctr_matches_nist_sp_800_38a_and_handles_a_tail() {
        // F.5.1 CTR-AES128.Encrypt.
        let key: [u8; 16] = hex("2b7e151628aed2a6abf7158809cf4f3c").try_into().unwrap();
        let iv = block("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff");
        let plain = hex(
            "6bc1bee22e409f96e93d7e117393172a\
             ae2d8a571e03ac9c9eb76fac45af8e51\
             30c81c46a35ce411e5fbc1191a0a52ef\
             f69f2445df4f9b17ad2b417be66c3710",
        );
        let cipher = hex(
            "874d6191b620e3261bef6864990db6ce\
             9806f66b7970fdff8617187bb9fffdff\
             5ae4df3edbd5d35e5b4f09020db03eab\
             1e031dda2fbe03d1792170a0f3009cee",
        );
        let aes = Aes128::new(&key);
        let mut data = plain.clone();
        aes.ctr_apply(&iv, &mut data);
        assert_eq!(data, cipher);
        aes.ctr_apply(&iv, &mut data);
        assert_eq!(data, plain);

        // A trailing partial block is XORed for its length only.
        let mut tail = plain[..19].to_vec();
        aes.ctr_apply(&iv, &mut tail);
        assert_eq!(&tail[..], &cipher[..19]);
    }

    #[test]
    fn aes256_cbc_matches_nist_sp_800_38a() {
        // F.2.5 CBC-AES256.Encrypt (first two blocks).
        let key: [u8; 32] = hex(
            "603deb1015ca71be2b73aef0857d7781\
             1f352c073b6108d72d9810a30914dff4",
        )
        .try_into()
        .unwrap();
        let iv = block("000102030405060708090a0b0c0d0e0f");
        let plain = hex(
            "6bc1bee22e409f96e93d7e117393172a\
             ae2d8a571e03ac9c9eb76fac45af8e51",
        );
        let cipher = hex(
            "f58c4c04d6e5f1ba779eabfb5f7bfbd6\
             9cfc4e967edb808d679f777bc6702c7d",
        );
        let aes = Aes256::new(&key);
        let mut data = plain.clone();
        aes.encrypt_cbc(&iv, &mut data);
        assert_eq!(data, cipher);
        aes.decrypt_cbc(&iv, &mut data);
        assert_eq!(data, plain);
    }

    #[test]
    fn rage_cipher_is_sixteen_aes256_rounds_and_leaves_the_tail() {
        let key: [u8; 32] = hex("1AB56FED7EC3FF01227B691533975DCE47D769653FF775426A96CD6D5307565D")
            .try_into()
            .unwrap();
        let mut data = *b"0123456789abcdefTAIL";
        rage_encrypt(&mut data, &key);
        // The 16-byte block equals 16 AES-256-ECB encryptions of the plaintext;
        // the 4-byte tail is untouched.
        let aes = Aes256::new(&key);
        let mut expected: Block = *b"0123456789abcdef";
        for _ in 0..16 {
            aes.encrypt_block(&mut expected);
        }
        assert_eq!(&data[..16], &expected);
        assert_eq!(&data[16..], b"TAIL");
        rage_decrypt(&mut data, &key);
        assert_eq!(&data, b"0123456789abcdefTAIL");
    }
}
