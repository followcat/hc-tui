//! Deterministic SHA-256 + lowercase RFC 4648 base32 authority tags for
//! `ssh+docker://` OpenSSH `ControlPath` namespacing.

use sha2::{Digest, Sha256};

const DOMAIN: &[u8] = b"ssh+docker\0";
const BASE32_ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// Encodes 64 bits (8 bytes) using unpadded lowercase RFC 4648 base32 (13 ASCII chars).
/// The low 4 bits of byte 7 occupy the high 4 bits of the 13th char with a zero low bit.
fn encode_base32_64(bytes: [u8; 8]) -> [u8; 13] {
    let bits = u64::from_be_bytes(bytes);
    let mut out = [0u8; 13];
    for (i, slot) in out.iter_mut().take(12).enumerate() {
        let shift = 59 - i * 5;
        *slot = BASE32_ALPHABET[((bits >> shift) & 0x1f) as usize];
    }
    out[12] = BASE32_ALPHABET[((bits & 0x0f) << 1) as usize];
    out
}

/// Returns the 16-byte `ControlPath` filename prefix `sd<13-base32>-` for a
/// canonical `ssh+docker://` SSH authority (`[ssh_user@]<ssh_host>[:port]`).
pub(super) fn ssh_docker_prefix(authority: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(DOMAIN);
    hasher.update(authority.as_bytes());
    let digest = hasher.finalize();
    let head: [u8; 8] = digest[..8]
        .try_into()
        .expect("SHA-256 digest is always 32 bytes");
    let tag = encode_base32_64(head);
    let tag_str = std::str::from_utf8(&tag).expect("base32 alphabet is ASCII");
    format!("sd{tag_str}-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base32_64_matches_rfc4648_bit_layout() {
        assert_eq!(&encode_base32_64([0u8; 8]), b"aaaaaaaaaaaaa");
        assert_eq!(
            &encode_base32_64([0, 0, 0, 0, 0, 0, 0, 1]),
            b"aaaaaaaaaaaac"
        );
        assert_eq!(&encode_base32_64([0xffu8; 8]), b"7777777777776");
    }

    #[test]
    fn ssh_docker_prefix_matches_known_answer_vectors() {
        let vectors = [
            ("host-a", "sdb4bvurjvrfxdk-"),
            ("alice@[::1]:2222", "sdxh22kbmhxknvo-"),
            ("alice@host-a:2222", "sdlncgktg3koub6-"),
            ("alias-93151", "sdjkijpqnfynlhi-"),
            ("alias-94659", "sd2koie6m56tsoo-"),
            (
                "very-long-ssh-user.name_01@very-long-ssh-host-alias-0123456789.example.internal:65535",
                "sdjby7jxc2gt7zs-",
            ),
        ];
        for (authority, expected) in vectors {
            let got = ssh_docker_prefix(authority);
            assert_eq!(got, expected, "authority={authority:?}");
            assert_eq!(got.len(), 16);
            assert!(got.starts_with("sd"));
            assert!(got.ends_with('-'));
            assert!(
                got[2..15]
                    .bytes()
                    .all(|b| matches!(b, b'a'..=b'z' | b'2'..=b'7')),
                "non-base32 char in {got:?}"
            );
        }
        assert_ne!(
            ssh_docker_prefix("alias-93151"),
            ssh_docker_prefix("alias-94659"),
            "32-bit FNV collision pair must remain distinct under 64-bit SHA-256"
        );
    }
}
