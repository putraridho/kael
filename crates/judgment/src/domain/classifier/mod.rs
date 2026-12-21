//! Deterministic, bounded hashed word n-gram classifier. Scores are not calibrated probabilities.

use kael_catalog::domain::model_table::TaskType;

mod weights;
pub use weights::DecodeError;

const BUCKETS: usize = 16384;
const CLASSES: usize = 10;
const MAX_BYTES: usize = 16384;
const MAX_WORDS: usize = 256;
const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const PRIME: u64 = 0x100_0000_01b3;

/// A predicted task and its uncalibrated softmax score and score margin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prediction {
    pub task: TaskType,
    pub confidence: f32,
    pub margin: f32,
}

/// Minimum uncalibrated softmax score and margin required to return a prediction.
#[derive(Debug, Clone, Copy)]
pub struct Thresholds {
    pub confidence: f32,
    pub margin: f32,
}

impl Default for Thresholds {
    fn default() -> Self { Self { confidence: 0.8, margin: 0.5 } }
}

/// A fixed-size linear model. Its class order is the versioned TaskType::ALL order.
#[derive(Clone, Debug)]
pub struct Model {
    weights: Vec<f32>,
    bias: [f32; CLASSES],
}

impl Default for Model {
    fn default() -> Self { Self { weights: vec![0.0; CLASSES * BUCKETS], bias: [0.0; CLASSES] } }
}

fn hash(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(OFFSET, |h, b| (h ^ u64::from(b)).wrapping_mul(PRIME))
}

/// Stable FNV-1a hash, also useful for deterministic data splitting.
pub fn stable_hash(text: &str) -> u64 { hash(text.bytes()) }

fn features(prompt: &str) -> Vec<usize> {
    let end = prompt.floor_char_boundary_compat(MAX_BYTES.min(prompt.len()));
    let mut out = Vec::with_capacity(MAX_WORDS * 2);
    let mut previous = None;
    for word in prompt[..end].split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|s| !s.is_empty()).take(MAX_WORDS) {
        let lower = word.to_lowercase();
        let h = hash(lower.bytes());
        out.push((h as usize) % BUCKETS);
        if let Some(prev) = previous {
            let combined = hash([1].into_iter().chain(u64::to_le_bytes(prev)).chain(h.to_le_bytes()));
            out.push((combined as usize) % BUCKETS);
        }
        previous = Some(h);
    }
    out.sort_unstable();
    out.dedup();
    out
}

trait Boundary { fn floor_char_boundary_compat(&self, index: usize) -> usize; }
impl Boundary for str {
    fn floor_char_boundary_compat(&self, mut index: usize) -> usize {
        while !self.is_char_boundary(index) { index -= 1; }
        index
    }
}

impl Model {
    fn scores(&self, features: &[usize]) -> [f32; CLASSES] {
        let mut scores = self.bias;
        for (class, score) in scores.iter_mut().enumerate() {
            for &feature in features { *score += self.weights[class * BUCKETS + feature]; }
        }
        scores
    }

    /// Return a prediction only when both finite thresholds are met. Empty prompts abstain.
    pub fn predict_with(&self, prompt: &str, thresholds: Thresholds) -> Option<Prediction> {
        if !thresholds.confidence.is_finite() || !thresholds.margin.is_finite() || !(0.0..=1.0).contains(&thresholds.confidence) || !(0.0..=1.0).contains(&thresholds.margin) { return None; }
        let features = features(prompt);
        if features.is_empty() { return None; }
        let scores = self.scores(&features);
        let max = scores.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let mut probabilities = scores.map(|s| (s - max).exp());
        let sum: f32 = probabilities.iter().sum();
        for p in &mut probabilities { *p /= sum; }
        let mut order: Vec<usize> = (0..CLASSES).collect();
        order.sort_by(|&a, &b| probabilities[b].total_cmp(&probabilities[a]).then(a.cmp(&b)));
        let confidence = probabilities[order[0]];
        let margin = confidence - probabilities[order[1]];
        (confidence >= thresholds.confidence && margin >= thresholds.margin).then_some(Prediction { task: TaskType::ALL[order[0]], confidence, margin })
    }

    /// One deterministic online softmax SGD step; caller controls order and learning rate.
    pub fn train_one(&mut self, prompt: &str, task: TaskType, rate: f32) {
        if !rate.is_finite() || rate <= 0.0 || rate > 1.0 { return; }
        let features = features(prompt);
        if features.is_empty() { return; }
        let scores = self.scores(&features);
        let max = scores.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let probs = scores.map(|s| (s - max).exp());
        let sum: f32 = probs.iter().sum();
        for (class, probability) in probs.iter().enumerate() {
            let delta = rate * (f32::from(u8::from(TaskType::ALL[class] == task)) - probability / sum) / (features.len() as f32).sqrt();
            self.bias[class] += delta;
            for &feature in &features { self.weights[class * BUCKETS + feature] += delta; }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_and_deterministic_inference() {
        let mut model = Model::default();
        for _ in 0..20 { model.train_one("explain the router", TaskType::Explain, 0.5); }
        let thresholds = Thresholds { confidence: 0.0, margin: 0.0 };
        let p = model.predict_with("explain the router", thresholds).unwrap();
        assert_eq!(p.task, TaskType::Explain);
        let bytes = model.to_bytes();
        assert_eq!(Model::from_bytes(&bytes).unwrap().predict_with("explain the router", thresholds), Some(p));
        assert!(Model::from_bytes(&bytes[..bytes.len()-1]).is_err());
        assert!(model.predict_with("", thresholds).is_none());
        assert!(Model::default().predict_with("hello", Thresholds::default()).is_none());
    }
}
