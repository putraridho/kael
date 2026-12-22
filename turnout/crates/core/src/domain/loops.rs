//! What moves for as long as a turn runs: the working mark, the light that crosses the words of
//! what is running, the mark of a running chat in a list, and the dots on the arrow back to the
//! newest text. All of them keep one slow
//! time, so the window never has two rhythms at once, and none of them blinks: a place gets
//! brighter once in a round at the most.

use std::f32::consts::TAU;

/// One round, in milliseconds.
pub const ROUND_MS: u64 = 3700;

/// How often a loop is drawn, in milliseconds. It moves a fraction of a pixel in that time, so
/// more frames would cost work and show nothing.
pub const BEAT_MS: u64 = 50;

/// How many characters the light crosses in one round. After shorter words it is out of sight
/// until the next round; what stands further along a line than this stays unlit.
const REACH: usize = 34;

/// Half the light's width in characters: it is about one word wide.
const HALF_WIDTH: f32 = 5.0;

/// How far through its round a loop is, 0 to 1.
pub fn round(now_ms: u64) -> f32 {
    (now_ms % ROUND_MS) as f32 / ROUND_MS as f32
}

/// How far dot `dot` of a row is from its place, -1 to 1: a slow wave runs along the row.
pub fn wave(dot: usize, now_ms: u64) -> f32 {
    ((round(now_ms) - dot as f32 / 6.0) * TAU).sin()
}

/// How swollen a row of dots is, 0 to 1: once in and out in a round.
pub fn swell(now_ms: u64) -> f32 {
    (1.0 - (round(now_ms) * TAU).cos()) / 2.0
}

/// How much of the light is on the character `at` places into the words, 0 to 1.
pub fn light(at: usize, now_ms: u64) -> f32 {
    let path = REACH as f32 + 2.0 * HALF_WIDTH;
    let middle = round(now_ms) * path - HALF_WIDTH;
    let away = (at as f32 - middle) / HALF_WIDTH;
    if at >= REACH || away.abs() >= 1.0 {
        0.0
    } else {
        (1.0 + (away * TAU / 2.0).cos()) / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How often `value` turns from rising to falling in the ten rounds from `ROUND_MS` on.
    fn peaks(value: impl Fn(u64) -> f32) -> usize {
        let seen: Vec<f32> = (0..ROUND_MS * 10 / 10)
            .map(|i| value(ROUND_MS + i * 10))
            .collect();
        seen.windows(3)
            .filter(|w| w[1] > w[0] && w[1] >= w[2])
            .count()
    }

    #[test]
    fn every_loop_peaks_once_a_round() {
        for dot in 0..3 {
            assert!(peaks(|now| wave(dot, now)) <= 10);
        }
        assert!(peaks(swell) <= 10);
        for at in [0, 3, 12, 25] {
            assert!(peaks(|now| light(at, now)) <= 10, "character {at}");
        }
    }

    #[test]
    fn nothing_jumps_between_two_beats() {
        for now in (0..ROUND_MS * 2).step_by(BEAT_MS as usize) {
            let next = now + BEAT_MS;
            assert!((wave(1, next) - wave(1, now)).abs() < 0.1);
            assert!((swell(next) - swell(now)).abs() < 0.05);
            for at in 0..40 {
                assert!((light(at, next) - light(at, now)).abs() < 0.2);
            }
        }
    }

    #[test]
    fn the_light_crosses_the_words_from_their_start() {
        let brightest = |at: usize| (0..ROUND_MS).max_by(|a, b| light(at, *a).total_cmp(&light(at, *b)));
        assert!(brightest(2) < brightest(10));
        assert!(brightest(10) < brightest(20));
        assert_eq!(light(0, 0), 0.0, "each round starts dark");
    }
}
