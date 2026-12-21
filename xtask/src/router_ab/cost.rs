//! What a run's tokens would cost at the models' list API prices, so arms that use different
//! providers compare on one scale. Token counts alone do not: each provider counts its own way
//! and charges its own rate.

use kael_catalog::domain::evidence::family_of;

use super::row::Spent;

/// Dollars at list price for one attempt's fresh input and output; `None` when the model has
/// no listed price or the attempt did not report its tokens. Cached input is left out: its
/// discount differs by provider and the counts here do not split cache reads from writes.
pub fn usd(spent: &Spent) -> Option<f64> {
    let price = family_of(&spent.model)?.0.price.as_ref()?;
    let (fresh, output) = (spent.fresh_input()?, spent.output_tokens?);
    Some((fresh as f64 * price.input + output as f64 * price.output) / 1_000_000.0)
}

/// The priced attempts' total, and how many attempts had no price.
pub fn total(spent: &[Spent]) -> (f64, usize) {
    spent.iter().fold((0.0, 0), |(sum, unpriced), s| match usd(s) {
        Some(d) => (sum + d, unpriced),
        None => (sum, unpriced + 1),
    })
}
