//! Where the models of an added plan go in a ranking that is already made.

use super::families::family_of;
use super::rank::{task_cost, token_price, Entry};

/// `added` put into `ranked`, both best first, without moving any of `ranked`: each measured one
/// joins the first group it ties with, in front of the first member that costs more, or stands
/// between two groups when it ties with neither. An unmeasured one
/// goes behind the unmeasured ones of its tier, in front of the hosts nobody publishes figures of.
pub(super) fn seat(added: Vec<Entry>, ranked: Vec<Entry>, band: f64) -> Vec<Entry> {
    let own_groups = ranked.len();
    let mut seated: Vec<(usize, Entry)> = added
        .into_iter()
        .enumerate()
        .map(|(at, entry)| {
            let (seat, group) = place(&entry, &ranked, band);
            let group = group.unwrap_or(if entry.measured.is_some() { own_groups + at } else { entry.group });
            (seat, Entry { group, ..entry })
        })
        .collect();
    seated.sort_by_key(|(seat, _)| *seat);
    let mut seated = seated.into_iter().peekable();
    let mut out = Vec::new();
    for (at, entry) in ranked.into_iter().enumerate() {
        while let Some((_, new)) = seated.next_if(|(seat, _)| *seat <= at) {
            out.push(new);
        }
        out.push(entry);
    }
    out.extend(seated.map(|(_, new)| new));
    out
}

/// The index in `ranked` that `entry` goes in front of, and the group it joins there.
fn place(entry: &Entry, ranked: &[Entry], band: f64) -> (usize, Option<usize>) {
    let Some(mine) = entry.measured.map(|m| m.score) else {
        let tier = entry.spec.tier;
        let behind = |e: &Entry| e.spec.tier < tier || (e.spec.tier == tier && e.spec.provider.is_uncensored_host());
        return (ranked.iter().position(|e| e.measured.is_none() && behind(e)).unwrap_or(ranked.len()), None);
    };
    let mut start = 0;
    while let Some(first) = ranked.get(start).filter(|e| e.measured.is_some()) {
        let members = || ranked[start..].iter().take_while(|e| e.group == first.group);
        let best = members().filter_map(|e| e.measured).map(|m| m.score).fold(f64::MIN, f64::max);
        if mine > best + band {
            return (start, None);
        }
        if mine >= best - band {
            let dearer = members().position(|e| costs_less(entry, e)).unwrap_or(members().count());
            return (start + dearer, Some(first.group));
        }
        start += members().count();
    }
    (start, None)
}

/// By cost per task when both have it, else by token price; a model whose cost is unknown is not
/// known to cost less.
fn costs_less(a: &Entry, b: &Entry) -> bool {
    let (a, b) = (family_of(a.spec.id).map(|f| f.0), family_of(b.spec.id).map(|f| f.0));
    match (task_cost(a), task_cost(b)) {
        (Some(a), Some(b)) => a < b,
        _ => match (token_price(a), token_price(b)) {
            (Some(a), Some(b)) => a < b,
            (known, _) => known.is_some(),
        },
    }
}
