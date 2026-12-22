//! Model names cut to the width of their list. Many differ only in the middle, or in who made
//! them, so where each is cut depends on the others: no two rows ever read the same.

/// Whether a text has the room it needs.
type Fits<'a> = &'a dyn Fn(&str) -> bool;

/// `names` as a list shows them: whole where row `i` has the width for it (`fits`). Otherwise
/// who made the model is cut first, since the rest says which model it is; then the middle.
pub fn shortened(names: &[&str], fits: impl Fn(usize, &str) -> bool) -> Vec<String> {
    let mut shown: Vec<String> = (0..)
        .zip(names)
        .map(|(i, name)| maker_first(name, &|text| fits(i, text)))
        .collect();
    for i in 0..shown.len() {
        let alike: Vec<usize> = (0..shown.len()).filter(|j| shown[*j] == shown[i]).collect();
        if alike.len() < 2 {
            continue;
        }
        let tells_apart = |cuts: &[String]| {
            cuts.iter().enumerate().all(|(n, cut)| {
                let taken = |j: usize| shown[j] == *cut && !alike.contains(&j);
                !cuts[..n].contains(cut) && !(0..shown.len()).any(taken)
            })
        };
        let all = |cut: &dyn Fn(&str, Fits) -> Option<String>| {
            let cuts = alike.iter().map(|j| cut(names[*j], &|text| fits(*j, text)));
            cuts.collect::<Option<Vec<_>>>()
                .filter(|cuts| tells_apart(cuts))
        };
        // The first cut, in the same place in all of them, that tells them apart: as near the
        // middle as it gets, else leaving only a piece from further in.
        let long = alike.iter().map(|j| names[*j].chars().count()).max();
        let long = long.unwrap_or(0);
        let half = shown[i].chars().count() / 2;
        let mut heads: Vec<usize> = (0..long).collect();
        heads.sort_by_key(|head| head.abs_diff(half));
        let cuts = heads
            .iter()
            .find_map(|head| all(&|name, fits| keeping(name, *head, fits)))
            .or_else(|| (1..long).find_map(|from| all(&|name, fits| piece(name, from, fits))));
        for (j, cut) in alike.iter().zip(cuts.into_iter().flatten()) {
            shown[*j] = cut;
        }
    }
    shown
}

/// `name` whole, or with as much of who made it as fits, or cut in the middle of the rest.
fn maker_first(name: &str, fits: Fits) -> String {
    if fits(name) {
        return name.to_owned();
    }
    let (maker, model) = name.rsplit_once('/').unwrap_or(("", name));
    let maker: Vec<char> = maker.chars().collect();
    // A letter or two of it says nothing.
    let some = (3..maker.len())
        .rev()
        .chain((!maker.is_empty()).then_some(0))
        .map(|kept| join(&maker[..kept], &[], "/") + model);
    some.into_iter()
        .find(|text| fits(text))
        .or_else(|| {
            let model: Vec<char> = model.chars().collect();
            (1..model.len()).rev().find_map(|kept| {
                let (head, tail) = (kept.div_ceil(2), kept / 2);
                let text = join(&model[..head], &model[model.len() - tail..], "");
                fits(&text).then_some(text)
            })
        })
        .unwrap_or_else(|| "\u{2026}".to_owned())
}

/// The first `head` letters of `name`, and as many of its last as fit.
fn keeping(name: &str, head: usize, fits: Fits) -> Option<String> {
    let name: Vec<char> = name.chars().collect();
    let head = head.min(name.len());
    (head + 1..=name.len())
        .map(|tail| join(&name[..head], &name[tail..], ""))
        .find(|text| fits(text))
}

/// As many letters of `name` as fit from the one at `from` on.
fn piece(name: &str, from: usize, fits: Fits) -> Option<String> {
    let name: Vec<char> = name.chars().collect();
    let from = from.min(name.len());
    (from..=name.len())
        .rev()
        .map(|to| format!("\u{2026}{}", join(&name[from..to], &[], "")))
        .find(|text| fits(text))
}

/// `head`, an ellipsis, `between` and `tail`. A dash or a dot at the cut goes too.
fn join(head: &[char], tail: &[char], between: &str) -> String {
    let (head, tail): (String, String) = (head.iter().collect(), tail.iter().collect());
    let at_cut = ['-', '.', '/', ' '];
    let (head, tail) = (
        head.trim_end_matches(at_cut),
        tail.trim_start_matches(at_cut),
    );
    format!("{head}\u{2026}{between}{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: [&str; 12] = [
        "yetalabs/kimi-k3.1-pro-abliterated",
        "lyber/kimi-k3.1-pro-abliterated",
        "deepseek/deepseek-v4.1-flash-uncensored",
        "deepseek/deepseek-v4.1-flash-1214-uncensored",
        "deepseek/deepseek-v4.1-flash-1214-abliterated",
        "deepseek/deepseek-v4.1-flash-1017-uncensored",
        "openuncensored/deepseek-v4.1-flash-1214-uncensored",
        "heabsy/deepseek-v4.1-flash-1214-uncensored",
        "jcartu/deepseek-v4.1-flash-1017-abliterated-lossless-csf",
        "huihui-ai/DeepSeek-R1-Distill-Llama-70B-abliterated",
        "huihui-ai/DeepSeek-R1-Distill-Qwen-32B-abliterated",
        "venice-uncensored",
    ];

    /// As if every letter were as wide.
    fn within(room: usize) -> Vec<String> {
        shortened(&NAMES, |_, text| text.chars().count() <= room)
    }

    #[test]
    fn no_two_names_of_a_list_read_the_same() {
        for room in 9..60 {
            let shown = within(room);
            for (i, text) in shown.iter().enumerate() {
                assert!(!shown[..i].contains(text), "{room}: {shown:#?}");
                assert!(text.chars().count() <= room, "{room}: {text}");
                let whole = NAMES[i].chars().count() <= room;
                assert_eq!(text == NAMES[i], whole, "cut only where there's no room");
            }
        }
    }

    #[test]
    fn who_made_a_model_is_cut_before_its_name() {
        assert_eq!(
            within(44)[6],
            "openunc\u{2026}/deepseek-v4.1-flash-1214-uncensored"
        );
        assert_eq!(
            within(43)[9],
            "\u{2026}/DeepSeek-R1-Distill-Llama-70B-abliterated"
        );
        let one = shortened(&["openuncensored/deepseek-v4.1"], |_, t| {
            t.chars().count() <= 9
        });
        assert_eq!(one, ["deep\u{2026}v4.1"], "no dash is left at the cut");
    }

    #[test]
    fn names_that_nothing_tells_apart_are_left_alone() {
        assert_eq!(shortened(&["a/b", "a/b"], |_, _| true), ["a/b", "a/b"]);
        assert_eq!(shortened(&["abcdef"], |_, _| false), ["\u{2026}"]);
        assert!(shortened(&[], |_, _| true).is_empty());
    }
}
