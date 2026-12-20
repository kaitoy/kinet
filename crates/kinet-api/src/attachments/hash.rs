//! Resumable FIPS 180-4 SHA-256 hashing across chunked multipart upload boundaries.

use anyhow::bail;
use sha2::digest::consts::U64;
use sha2::digest::generic_array::GenericArray;

/// FIPS 180-4 SHA-256 initial hash values (`H0..H7`).
const INITIAL_WORDS: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/// SHA-256 internal block size in bytes.
const BLOCK_BYTES: usize = 64;

/// Serialized SHA-256 chaining state size in bytes (8 big-endian 32-bit words).
const STATE_BYTES: usize = 32;

/// Stateless helper for incrementally computing SHA-256 across persisted 64-byte-aligned parts.
pub struct ResumableSha256;

impl ResumableSha256 {
    /// Return the FIPS 180-4 SHA-256 initial hash state encoded as 32 big-endian bytes.
    pub fn initial_state() -> [u8; 32] {
        encode_state(&INITIAL_WORDS)
    }

    /// Absorb a 64-byte-aligned chunk into the serialized 32-byte SHA-256 state.
    pub fn update_aligned(state: &[u8], chunk: &[u8]) -> Result<[u8; 32], anyhow::Error> {
        let mut words = decode_state(state)?;
        if !chunk.len().is_multiple_of(BLOCK_BYTES) {
            bail!(
                "SHA-256 intermediate chunk length {} is not a multiple of {BLOCK_BYTES} bytes",
                chunk.len()
            );
        }
        for block in chunk.as_chunks::<BLOCK_BYTES>().0 {
            sha2::compress256(
                &mut words,
                std::slice::from_ref(GenericArray::<u8, U64>::from_slice(block)),
            );
        }
        Ok(encode_state(&words))
    }

    /// Finalize the SHA-256 digest over the remaining bytes and total message length in bytes.
    pub fn finalize_chunk(
        state: &[u8],
        final_chunk: &[u8],
        total_bytes: u64,
    ) -> Result<String, anyhow::Error> {
        let mut words = decode_state(state)?;
        let total_bits = total_bytes
            .checked_mul(8)
            .ok_or_else(|| anyhow::anyhow!("SHA-256 total byte length overflow"))?;

        let (blocks, remainder) = final_chunk.as_chunks::<BLOCK_BYTES>();
        for block in blocks {
            sha2::compress256(
                &mut words,
                std::slice::from_ref(GenericArray::<u8, U64>::from_slice(block)),
            );
        }

        let mut pad = [0u8; BLOCK_BYTES];
        pad[..remainder.len()].copy_from_slice(remainder);
        pad[remainder.len()] = 0x80;

        if remainder.len() >= 56 {
            sha2::compress256(
                &mut words,
                std::slice::from_ref(GenericArray::<u8, U64>::from_slice(&pad)),
            );
            pad = [0u8; BLOCK_BYTES];
        }

        pad[56..BLOCK_BYTES].copy_from_slice(&total_bits.to_be_bytes());
        sha2::compress256(
            &mut words,
            std::slice::from_ref(GenericArray::<u8, U64>::from_slice(&pad)),
        );

        Ok(hex::encode(encode_state(&words)))
    }
}

fn decode_state(state: &[u8]) -> Result<[u32; 8], anyhow::Error> {
    if state.len() != STATE_BYTES {
        bail!(
            "SHA-256 state length {} must be exactly {STATE_BYTES} bytes",
            state.len()
        );
    }
    let mut words = [0u32; 8];
    for (word, bytes) in words.iter_mut().zip(state.as_chunks::<4>().0) {
        *word = u32::from_be_bytes(*bytes);
    }
    Ok(words)
}

fn encode_state(words: &[u32; 8]) -> [u8; 32] {
    let mut out = [0u8; STATE_BYTES];
    for (dst, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(words.iter()) {
        dst.copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};

    use super::*;

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| ((i * 31 + 17) % 256) as u8).collect()
    }

    #[test]
    fn single_part_matches_sha256() {
        for len in [1, 55, 56, 63, 64, 65, 127, 128, 1000] {
            let data = pattern(len);
            let state = ResumableSha256::initial_state();
            let got = ResumableSha256::finalize_chunk(&state, &data, len as u64)
                .expect("finalize_chunk should succeed");
            let expected = hex::encode(Sha256::digest(&data));
            assert_eq!(got, expected, "mismatch for single-part len={len}");
        }
    }

    #[test]
    fn multi_part_aligned_boundaries_match_sha256() {
        for (first_len, tail_len) in [
            (128, 1),
            (128, 55),
            (128, 56),
            (128, 64),
            (128, 128),
            (256, 13),
        ] {
            let data = pattern(first_len + tail_len);
            let (first, tail) = data.split_at(first_len);
            let state = ResumableSha256::initial_state();
            let state = ResumableSha256::update_aligned(&state, first)
                .expect("update_aligned should succeed");
            let got = ResumableSha256::finalize_chunk(&state, tail, data.len() as u64)
                .expect("finalize_chunk should succeed");
            let expected = hex::encode(Sha256::digest(&data));
            assert_eq!(
                got, expected,
                "mismatch for split ({first_len} + {tail_len})"
            );
        }
    }

    #[test]
    fn update_aligned_rejects_unaligned_chunks() {
        let state = ResumableSha256::initial_state();
        for len in [1, 63, 65, 127] {
            let err = ResumableSha256::update_aligned(&state, &vec![0u8; len]);
            assert!(err.is_err(), "expected error for unaligned len={len}");
        }
    }
}
