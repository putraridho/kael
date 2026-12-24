//! Portable little-endian classifier weights, version 1.
use super::{Model, BUCKETS, CLASSES};

const MAGIC: &[u8; 8] = b"JEVCLF01";

/// Invalid, incompatible, truncated, or non-finite weights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeError;

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("invalid classifier weights") }
}
impl std::error::Error for DecodeError {}

impl Model {
    /// Encode versioned weights without including training prompts.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + 4 * (CLASSES + CLASSES * BUCKETS));
        out.extend_from_slice(MAGIC);
        for value in self.bias.iter().chain(&self.weights) { out.extend_from_slice(&value.to_le_bytes()); }
        out
    }

    /// Decode exactly one version 1 model, rejecting malformed or non-finite weights.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        if bytes.len() != 8 + 4 * (CLASSES + CLASSES * BUCKETS) || &bytes[..8] != MAGIC { return Err(DecodeError); }
        let values: Vec<f32> = bytes[8..].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        if values.iter().any(|v| !v.is_finite() || v.abs() > 1000.0) { return Err(DecodeError); }
        let mut bias = [0.0; CLASSES];
        bias.copy_from_slice(&values[..CLASSES]);
        Ok(Self { bias, weights: values[CLASSES..].to_vec() })
    }
}
