//! Secrets that Kael makes up for its own local connections.

/// A secret no other user of this machine can guess: the standard library's random hash keys, mixed
/// with the time and the pid.
pub fn new_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    (0..2)
        .map(|i: u64| {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u128(nanos);
            h.write_u32(std::process::id());
            h.write_u64(i);
            format!("{:016x}", h.finish())
        })
        .collect()
}
