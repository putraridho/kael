//! One field of an MCP server's form, as the question card checks it: what a click on each of
//! its choices stands for, and whether an answer fits, field by field and in plain words, so a
//! wrong answer is caught where it was given.

use super::asks::Reply;

/// The choice that leaves an optional field empty.
pub const LEAVE_EMPTY: &str = "Leave empty";
/// The choices of a yes-or-no field.
pub const YES: &str = "Yes";
pub const NO: &str = "No";
/// What the card says when a needed field has no answer.
pub const NEEDED: &str = "This one is needed to send the form.";

/// A form field's rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// What kind of answer it takes.
    pub kind: Kind,
    /// Whether the form can't be sent without it.
    pub required: bool,
    /// The fewest and most characters of a text answer.
    pub min_len: Option<usize>,
    pub max_len: Option<usize>,
    /// The smallest and largest number.
    pub min: Option<Limit>,
    pub max: Option<Limit>,
}

/// What kind of answer a field takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Typed text.
    Text,
    /// A whole number.
    Whole,
    /// Any number.
    Number,
    /// Yes or No.
    YesNo,
    /// One of the choices.
    One(Vec<Pickable>),
    /// Any of the choices, between `min` and `max` of them.
    Many {
        choices: Vec<Pickable>,
        min: Option<usize>,
        max: Option<usize>,
    },
}

/// A choice: the words on the card and the value the server wants for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pickable {
    pub value: String,
    pub label: String,
}

/// A number limit. Compared bit for bit, so a field can sit in a card that is compared whole.
#[derive(Debug, Clone, Copy)]
pub struct Limit(pub f64);

impl PartialEq for Limit {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for Limit {}

/// A field's value once its answer fits.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Text(String),
    Texts(Vec<String>),
    Bool(bool),
    Whole(i64),
    Number(f64),
}

impl Field {
    /// The value `reply` gives this field, `None` when it stays empty. `Err` says what is wrong,
    /// in words for the card to show next to the field.
    pub fn read(&self, reply: &Reply) -> Result<Option<Value>, String> {
        let (labels, typed) = match reply {
            Reply::Skipped => (&[][..], None),
            Reply::Picked { labels, other } => (
                &labels[..],
                other.as_deref().map(str::trim).filter(|t| !t.is_empty()),
            ),
        };
        let leave = labels.iter().any(|l| l == LEAVE_EMPTY);
        let picked: Vec<&str> = labels
            .iter()
            .map(String::as_str)
            .filter(|l| *l != LEAVE_EMPTY)
            .collect();
        if leave && (!picked.is_empty() || typed.is_some()) {
            return Err(format!("Pick choices or {LEAVE_EMPTY}, not both."));
        }
        if picked.is_empty() && typed.is_none() {
            return if self.required {
                Err(NEEDED.into())
            } else {
                Ok(None)
            };
        }
        // A typed answer stands in for a picked one on a single-answer field.
        let one = typed.or_else(|| picked.first().copied()).unwrap_or_default();
        let bad = |what: &str| match self.range() {
            r if r.is_empty() => what.to_owned(),
            r => format!("{what} {r}"),
        };
        let value = match &self.kind {
            Kind::Text => Value::Text(self.text(one)?),
            Kind::Whole => Value::Whole(
                one.parse()
                    .map_err(|_| bad("Enter a whole number, like 3."))?,
            ),
            Kind::Number => Value::Number(
                one.parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| bad("Enter a number."))?,
            ),
            Kind::YesNo => match one.to_ascii_lowercase().as_str() {
                "yes" | "true" | "y" => Value::Bool(true),
                "no" | "false" | "n" => Value::Bool(false),
                _ => return Err(format!("Pick {YES} or {NO}.")),
            },
            Kind::One(choices) => Value::Text(
                find(choices, one)
                    .ok_or_else(|| "Pick one of the choices.".to_owned())?
                    .value
                    .clone(),
            ),
            Kind::Many { choices, min, max } => {
                let typed = typed.into_iter().flat_map(|t| t.split(','));
                let mut chosen = Vec::new();
                for word in picked.iter().copied().chain(typed) {
                    let word = word.trim();
                    if word.is_empty() {
                        continue;
                    }
                    let choice =
                        find(choices, word).ok_or_else(|| format!("\"{word}\" isn't a choice."))?;
                    if !chosen.contains(&choice) {
                        chosen.push(choice);
                    }
                }
                let n = chosen.len();
                if min.is_some_and(|m| n < m) || max.is_some_and(|m| n > m) {
                    return Err(format!("{}. {n} picked now.", count_rule(*min, *max)));
                }
                // In the form's own order, whatever order they were clicked in.
                Value::Texts(
                    choices
                        .iter()
                        .filter(|c| chosen.contains(c))
                        .map(|c| c.value.clone())
                        .collect(),
                )
            }
        };
        let number = match value {
            Value::Whole(n) => Some(n as f64),
            Value::Number(n) => Some(n),
            _ => None,
        };
        if number.is_some_and(|n| {
            self.min.is_some_and(|m| n < m.0) || self.max.is_some_and(|m| n > m.0)
        }) {
            return Err(self.range());
        }
        Ok(Some(value))
    }

    /// Whether the answer is typed (text or a number) rather than picked from a list.
    pub fn typed(&self) -> bool {
        matches!(self.kind, Kind::Text | Kind::Whole | Kind::Number)
    }

    /// What the field takes, in a few words for next to the question ("2 to 12 characters",
    /// "1 to 5", "pick 1 or 2"); empty when nothing limits it.
    pub fn rule(&self) -> String {
        match &self.kind {
            Kind::Text => length_rule(self.min_len, self.max_len),
            Kind::Whole | Kind::Number => number_rule(self.min, self.max),
            Kind::Many { min, max, .. } => count_rule(*min, *max),
            Kind::YesNo | Kind::One(_) => String::new(),
        }
    }

    /// Typed text, when its length fits.
    fn text(&self, text: &str) -> Result<String, String> {
        let n = text.chars().count();
        if self.min_len.is_some_and(|m| n < m) || self.max_len.is_some_and(|m| n > m) {
            let rule = length_rule(self.min_len, self.max_len);
            let s = if n == 1 { "" } else { "s" };
            return Err(format!("Use {rule}. This has {n} character{s}."));
        }
        Ok(text.to_owned())
    }

    /// What a number must be, as a sentence.
    fn range(&self) -> String {
        match number_rule(self.min, self.max) {
            r if r.is_empty() => String::new(),
            r => format!("It must be {r}."),
        }
    }
}

/// The choice whose words or value are `text`, matched exactly first, then ignoring case.
fn find<'a>(choices: &'a [Pickable], text: &str) -> Option<&'a Pickable> {
    choices
        .iter()
        .find(|c| c.label == text || c.value == text)
        .or_else(|| {
            choices.iter().find(|c| {
                c.label.eq_ignore_ascii_case(text) || c.value.eq_ignore_ascii_case(text)
            })
        })
}

/// A number written plainly: 3, not 3.0.
fn number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}

fn length_rule(min: Option<usize>, max: Option<usize>) -> String {
    let chars = |n: usize| if n == 1 { "character" } else { "characters" };
    match (min, max) {
        (Some(a), Some(b)) if a == b => format!("exactly {a} {}", chars(a)),
        (Some(a), Some(b)) => format!("{a} to {b} characters"),
        (Some(a), None) => format!("at least {a} {}", chars(a)),
        (None, Some(b)) => format!("at most {b} {}", chars(b)),
        (None, None) => String::new(),
    }
}

fn number_rule(min: Option<Limit>, max: Option<Limit>) -> String {
    match (min, max) {
        (Some(a), Some(b)) => format!("{} to {}", number(a.0), number(b.0)),
        (Some(a), None) => format!("{} or more", number(a.0)),
        (None, Some(b)) => format!("{} or less", number(b.0)),
        (None, None) => String::new(),
    }
}

fn count_rule(min: Option<usize>, max: Option<usize>) -> String {
    match (min, max) {
        (Some(a), Some(b)) if a == b => format!("Pick exactly {a}"),
        (Some(a), Some(b)) => format!("Pick {a} to {b}"),
        (Some(a), None) => format!("Pick at least {a}"),
        (None, Some(b)) => format!("Pick at most {b}"),
        (None, None) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(kind: Kind) -> Field {
        Field {
            kind,
            required: true,
            min_len: None,
            max_len: None,
            min: None,
            max: None,
        }
    }

    fn pick(labels: &[&str]) -> Reply {
        Reply::Picked {
            labels: labels.iter().map(|l| (*l).to_owned()).collect(),
            other: None,
        }
    }

    fn typed(text: &str) -> Reply {
        Reply::Picked {
            labels: Vec::new(),
            other: Some(text.into()),
        }
    }

    fn colours() -> Vec<Pickable> {
        [("#e00", "Red"), ("#0a0", "Green"), ("#00e", "Blue")]
            .iter()
            .map(|(value, label)| Pickable {
                value: (*value).into(),
                label: (*label).into(),
            })
            .collect()
    }

    #[test]
    fn a_click_on_a_labelled_choice_gives_its_value_not_its_words() {
        let f = field(Kind::One(colours()));
        assert_eq!(f.read(&pick(&["Green"])), Ok(Some(Value::Text("#0a0".into()))));
        assert_eq!(f.read(&typed("blue")), Ok(Some(Value::Text("#00e".into()))));
        assert_eq!(f.read(&typed("#e00")), Ok(Some(Value::Text("#e00".into()))));
        assert_eq!(f.read(&typed("Purple")), Err("Pick one of the choices.".into()));
    }

    #[test]
    fn clicks_on_a_multi_choice_field_give_a_list_of_values_in_the_form_order() {
        let mut f = field(Kind::Many {
            choices: colours(),
            min: Some(1),
            max: Some(2),
        });
        assert_eq!(
            f.read(&pick(&["Blue", "Red"])),
            Ok(Some(Value::Texts(vec!["#e00".into(), "#00e".into()])))
        );
        assert_eq!(
            f.read(&pick(&["Blue", "Red", "Green"])),
            Err("Pick 1 to 2. 3 picked now.".into())
        );
        assert_eq!(f.read(&pick(&[])), Err(NEEDED.into()));
        assert_eq!(
            f.read(&typed("green, red")),
            Ok(Some(Value::Texts(vec!["#e00".into(), "#0a0".into()])))
        );
        assert_eq!(f.read(&typed("teal")), Err("\"teal\" isn't a choice.".into()));
        f.required = false;
        assert_eq!(f.read(&pick(&[LEAVE_EMPTY])), Ok(None));
        assert_eq!(
            f.read(&pick(&[LEAVE_EMPTY, "Red"])),
            Err(format!("Pick choices or {LEAVE_EMPTY}, not both."))
        );
    }

    #[test]
    fn text_length_is_checked_with_the_limits_in_the_message() {
        let mut f = field(Kind::Text);
        f.min_len = Some(2);
        f.max_len = Some(12);
        assert_eq!(f.rule(), "2 to 12 characters");
        assert_eq!(
            f.read(&typed("x")),
            Err("Use 2 to 12 characters. This has 1 character.".into())
        );
        assert_eq!(
            f.read(&typed("a-very-long-name")),
            Err("Use 2 to 12 characters. This has 16 characters.".into())
        );
        assert_eq!(f.read(&typed("web")), Ok(Some(Value::Text("web".into()))));
        assert_eq!(f.read(&typed("   ")), Err(NEEDED.into()));
    }

    #[test]
    fn numbers_are_parsed_and_kept_in_range() {
        let mut f = field(Kind::Whole);
        f.min = Some(Limit(1.0));
        f.max = Some(Limit(5.0));
        assert_eq!(f.rule(), "1 to 5");
        assert_eq!(f.read(&typed(" 3 ")), Ok(Some(Value::Whole(3))));
        assert_eq!(f.read(&typed("9")), Err("It must be 1 to 5.".into()));
        assert_eq!(
            f.read(&typed("three")),
            Err("Enter a whole number, like 3. It must be 1 to 5.".into())
        );
        let mut n = field(Kind::Number);
        n.min = Some(Limit(0.5));
        assert_eq!(n.read(&typed("0.75")), Ok(Some(Value::Number(0.75))));
        assert_eq!(n.read(&typed("0.1")), Err("It must be 0.5 or more.".into()));
        assert_eq!(n.read(&typed("NaN")), Err("Enter a number. It must be 0.5 or more.".into()));
    }

    #[test]
    fn yes_and_no_and_optional_fields() {
        let mut f = field(Kind::YesNo);
        assert_eq!(f.read(&pick(&[YES])), Ok(Some(Value::Bool(true))));
        assert_eq!(f.read(&typed("false")), Ok(Some(Value::Bool(false))));
        assert_eq!(f.read(&typed("maybe")), Err("Pick Yes or No.".into()));
        assert_eq!(f.read(&Reply::Skipped), Err(NEEDED.into()));
        f.required = false;
        assert_eq!(f.read(&Reply::Skipped), Ok(None));
        assert_eq!(f.read(&pick(&[LEAVE_EMPTY])), Ok(None));
    }
}
