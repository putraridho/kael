//! Secrets that Kael makes up for its own local connections.

use subtle::ConstantTimeEq;

/// Fills an array of `N` bytes from the operating system CSPRNG.
pub fn random_bytes<const N: usize>() -> std::io::Result<[u8; N]> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(std::io::Error::other)?;
    Ok(buf)
}

/// Compares two byte slices in constant time.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    bool::from(a.ct_eq(b))
}

/// Generates 32 lowercase hexadecimal characters from 16 OS CSPRNG bytes.
pub fn try_new_token() -> std::io::Result<String> {
    let bytes = random_bytes::<16>()?;
    let mut out = String::with_capacity(32);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    Ok(out)
}

/// Generates 32 lowercase hexadecimal characters from the OS CSPRNG, panicking if unavailable.
pub fn new_token() -> String {
    try_new_token().expect("OS CSPRNG unavailable")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_bytes_returns_requested_length_and_varies() {
        let a = random_bytes::<16>().expect("csprng bytes");
        let b = random_bytes::<16>().expect("csprng bytes");
        assert_eq!(a.len(), 16);
        assert_ne!(a, b);
    }

    #[test]
    fn ct_eq_matches_equal_slices_only() {
        assert!(ct_eq(b"", b""));
        assert!(ct_eq(b"secret-token", b"secret-token"));
        assert!(!ct_eq(b"secret-token", b"secret-tokeN"));
        assert!(!ct_eq(b"secret", b"secret-longer"));
        assert!(!ct_eq(b"secret-longer", b"secret"));
    }

    #[test]
    fn tokens_are_32_lowercase_hex_chars_and_do_not_repeat() {
        let first = try_new_token().expect("token");
        let second = new_token();
        for tok in [&first, &second] {
            assert_eq!(tok.len(), 32);
            assert!(tok.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()), "{tok}");
        }
        assert_ne!(first, second);
    }
}
