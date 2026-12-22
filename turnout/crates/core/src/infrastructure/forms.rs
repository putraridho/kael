//! An MCP server's request for information (an elicitation) shown as the question card: each
//! field of a form is one question, a link to open is one question with one button. Each
//! question carries its field's rules ([`Field`]), so the card checks an answer where it is
//! given and a click sends the value the form asks for, not the words on the button.

use kael_embed as engine;

use crate::domain::asks::{Choice, Question, Reply};
use crate::domain::form::{Field, Kind, Limit, Pickable, Value, LEAVE_EMPTY, NO, YES};

/// The one choice of a link to open, or of a form with no fields.
pub const DONE_OPENING: &str = "I've opened it";
pub const SEND: &str = "Send";

/// What the card shows for a request: the server's message and the questions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormCard {
    pub note: String,
    pub questions: Vec<Question>,
}

/// The card for `req`. `Err` says why the card cannot show it (the request is then cancelled,
/// and the person is told why).
pub fn card(req: &engine::ElicitationRequest) -> Result<FormCard, String> {
    let one = |text: String, label: &str| Question {
        header: String::new(),
        text,
        choices: vec![choice(label, "")],
        multi: false,
        field: None,
        other: false,
    };
    let questions = match &req.kind {
        engine::ElicitationKind::Form(fields) if fields.is_empty() => {
            vec![one(req.message.clone(), SEND)]
        }
        engine::ElicitationKind::Form(fields) => fields.iter().map(field_question).collect(),
        engine::ElicitationKind::Url(url) => vec![one(
            format!("Open {url} in your browser, then come back here."),
            DONE_OPENING,
        )],
        engine::ElicitationKind::Unsupported(why) => return Err(why.clone()),
    };
    Ok(FormCard {
        note: req.message.clone(),
        questions,
    })
}

/// What the transcript says when the card can't show a form, so it doesn't vanish unexplained.
pub fn cannot_show(server: &str, why: &str) -> String {
    let why = why.trim().trim_end_matches('.');
    let mut chars = why.chars();
    let why = match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    };
    format!("{server} sent a form Turnout can't show ({why}), so it was cancelled.")
}

/// What the transcript says when answers still don't fit after the last try.
pub fn gave_up(server: &str, problem: &str, tries: usize) -> String {
    format!(
        "{server}'s form was cancelled: an answer still didn't fit after {tries} tries ({}).",
        problem.trim().trim_end_matches('.')
    )
}

/// What the transcript says when the server takes its form back before it is answered.
pub fn withdrawn(server: &str) -> String {
    format!("{server} took its form back before it was answered.")
}

fn choice(label: &str, description: &str) -> Choice {
    Choice {
        label: label.to_owned(),
        description: description.to_owned(),
    }
}

/// One field as a question: its choices when it has some, Yes and No for a yes-or-no field,
/// the default as a choice, and [`LEAVE_EMPTY`] when it may be left out. Anything else is
/// typed in the card's own box.
fn field_question(field: &engine::ElicitationField) -> Question {
    let label = name(field);
    let text = if field.description.trim().is_empty() {
        label.to_owned()
    } else {
        format!("{label}: {}", field.description.trim())
    };
    let default = field.default.trim();
    let mark = |on: bool| if on { "Default" } else { "" };
    let mut choices: Vec<Choice> = match &field.kind {
        engine::FieldKind::Choice(values) => values
            .iter()
            .map(|v| choice(v, mark(v == default)))
            .collect(),
        engine::FieldKind::LabeledChoice(items) => items
            .iter()
            .map(|c| choice(&c.label, mark(c.value == default)))
            .collect(),
        // The engine writes a list's default as the choices' numbers, from 1.
        engine::FieldKind::MultiChoice { choices, .. } => choices
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let n = (i + 1).to_string();
                choice(&c.label, mark(default.split_whitespace().any(|d| d == n)))
            })
            .collect(),
        engine::FieldKind::Boolean => {
            let default = default.to_ascii_lowercase();
            vec![
                choice(YES, mark(matches!(default.as_str(), "true" | "yes"))),
                choice(NO, mark(matches!(default.as_str(), "false" | "no"))),
            ]
        }
        engine::FieldKind::Text | engine::FieldKind::Integer | engine::FieldKind::Number => {
            if default.is_empty() {
                Vec::new()
            } else {
                vec![choice(default, "Default")]
            }
        }
    };
    if !field.required {
        choices.push(choice(LEAVE_EMPTY, "Optional"));
    }
    let rules = rules(field);
    Question {
        header: label.to_owned(),
        text,
        choices,
        multi: matches!(field.kind, engine::FieldKind::MultiChoice { .. }),
        // Only a text or number field takes a typed answer; a list is closed.
        other: rules.typed(),
        field: Some(rules),
    }
}

/// The field's title, or its name when it has none.
fn name(field: &engine::ElicitationField) -> &str {
    if field.title.trim().is_empty() {
        &field.name
    } else {
        &field.title
    }
}

/// The field's rules in Turnout's own terms.
fn rules(field: &engine::ElicitationField) -> Field {
    let kind = match &field.kind {
        engine::FieldKind::Text => Kind::Text,
        engine::FieldKind::Integer => Kind::Whole,
        engine::FieldKind::Number => Kind::Number,
        engine::FieldKind::Boolean => Kind::YesNo,
        engine::FieldKind::Choice(_) | engine::FieldKind::LabeledChoice(_) => Kind::One(
            field
                .options()
                .into_iter()
                .map(|(value, label)| Pickable { value, label })
                .collect(),
        ),
        engine::FieldKind::MultiChoice { choices, min, max } => Kind::Many {
            choices: choices
                .iter()
                .map(|c| Pickable {
                    value: c.value.clone(),
                    label: c.label.clone(),
                })
                .collect(),
            min: *min,
            max: *max,
        },
    };
    let text = kind == Kind::Text;
    Field {
        kind,
        required: field.required,
        min_len: field.min_length.filter(|_| text),
        max_len: field.max_length.filter(|_| text),
        min: field.min.map(Limit),
        max: field.max.map(Limit),
    }
}

/// The card's replies from the engine's answers.
pub fn replies(answers: &[engine::QuestionAnswer]) -> Vec<Reply> {
    answers
        .iter()
        .map(|a| match a {
            engine::QuestionAnswer::Picked { labels, other } => Reply::Picked {
                labels: labels.clone(),
                other: other.clone(),
            },
            _ => Reply::Skipped,
        })
        .collect()
}

/// The server's answer from the person's `answers` (one per question): declined when they
/// skipped every question or a needed one, the fields' values otherwise, with skipped
/// optional fields left out. `Err` names the question whose answer does not fit and why, so
/// the card can ask again.
pub fn answer(
    req: &engine::ElicitationRequest,
    answers: &[engine::QuestionAnswer],
) -> Result<engine::ElicitationAnswer, (usize, String)> {
    if answers.iter().any(|a| {
        matches!(
            a,
            engine::QuestionAnswer::NobodyThere | engine::QuestionAnswer::Cancelled
        )
    }) {
        return Ok(engine::ElicitationAnswer::Cancel);
    }
    let replies = replies(answers);
    if replies.iter().all(|r| *r == Reply::Skipped) {
        return Ok(engine::ElicitationAnswer::Decline);
    }
    let engine::ElicitationKind::Form(fields) = &req.kind else {
        return Ok(engine::ElicitationAnswer::Accept(Vec::new()));
    };
    let mut values = Vec::new();
    for (q, field) in fields.iter().enumerate() {
        let reply = replies.get(q).cloned().unwrap_or(Reply::Skipped);
        if reply == Reply::Skipped && field.required {
            return Ok(engine::ElicitationAnswer::Decline);
        }
        match rules(field).read(&reply) {
            Ok(Some(value)) => values.push((field.name.clone(), engine_value(value))),
            Ok(None) => {}
            Err(problem) => return Err((q, problem)),
        }
    }
    Ok(engine::ElicitationAnswer::Accept(values))
}

fn engine_value(value: Value) -> engine::ElicitationValue {
    match value {
        Value::Text(t) => engine::ElicitationValue::Text(t),
        Value::Texts(t) => engine::ElicitationValue::Texts(t),
        Value::Bool(b) => engine::ElicitationValue::Boolean(b),
        Value::Whole(n) => engine::ElicitationValue::Integer(n),
        Value::Number(n) => engine::ElicitationValue::Number(n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(name: &str, kind: engine::FieldKind, required: bool) -> engine::ElicitationField {
        engine::ElicitationField {
            name: name.into(),
            title: String::new(),
            description: String::new(),
            required,
            kind,
            default: String::new(),
            min: None,
            max: None,
            min_length: None,
            max_length: None,
        }
    }

    fn form(fields: Vec<engine::ElicitationField>) -> engine::ElicitationRequest {
        engine::ElicitationRequest {
            id: "e1".into(),
            server: "deploy".into(),
            message: "Where should it go?".into(),
            kind: engine::ElicitationKind::Form(fields),
        }
    }

    fn picked(label: &str) -> engine::QuestionAnswer {
        engine::QuestionAnswer::label(label)
    }

    fn labels(q: &Question) -> Vec<&str> {
        q.choices.iter().map(|c| c.label.as_str()).collect()
    }

    #[test]
    fn each_field_is_a_question_with_the_choices_it_takes_and_its_rules() {
        let mut region = field(
            "region",
            engine::FieldKind::Choice(vec!["eu".into(), "us".into()]),
            true,
        );
        region.title = "Region".into();
        region.default = "us".into();
        let mut replicas = field("replicas", engine::FieldKind::Integer, false);
        replicas.description = "How many copies".into();
        replicas.min = Some(1.0);
        replicas.max = Some(5.0);
        let Ok(card) = card(&form(vec![
            region,
            field("dry_run", engine::FieldKind::Boolean, true),
            replicas,
        ])) else {
            panic!("a form with fields has a card")
        };
        assert_eq!(card.note, "Where should it go?");
        let [r, d, n] = &card.questions[..] else {
            panic!("{card:?}")
        };
        assert_eq!((r.text.as_str(), labels(r)), ("Region", vec!["eu", "us"]));
        assert_eq!(r.choices[1].description, "Default");
        assert_eq!(labels(d), [YES, NO]);
        assert_eq!(n.text, "replicas: How many copies");
        assert_eq!(
            labels(n),
            [LEAVE_EMPTY],
            "a number is typed; an optional one may stay empty"
        );
        assert_eq!(n.field.as_ref().map(Field::rule).as_deref(), Some("1 to 5"));
        assert!(!r.multi && !n.multi);
    }

    #[test]
    fn picks_and_typed_text_become_typed_values() {
        let req = form(vec![
            field(
                "region",
                engine::FieldKind::Choice(vec!["eu".into(), "us".into()]),
                true,
            ),
            field("dry_run", engine::FieldKind::Boolean, true),
            field("replicas", engine::FieldKind::Integer, false),
            field("note", engine::FieldKind::Text, false),
        ]);
        let answers = [
            picked("eu"),
            picked(NO),
            engine::QuestionAnswer::other(" 3 "),
            picked(LEAVE_EMPTY),
        ];
        assert_eq!(
            answer(&req, &answers),
            Ok(engine::ElicitationAnswer::Accept(vec![
                ("region".into(), engine::ElicitationValue::Text("eu".into())),
                ("dry_run".into(), engine::ElicitationValue::Boolean(false)),
                ("replicas".into(), engine::ElicitationValue::Integer(3)),
            ]))
        );
    }

    #[test]
    fn an_answer_that_does_not_fit_names_its_question() {
        let mut replicas = field("replicas", engine::FieldKind::Integer, true);
        replicas.title = "Copies".into();
        replicas.max = Some(5.0);
        let req = form(vec![field("note", engine::FieldKind::Text, false), replicas]);
        let wrong = answer(&req, &[picked(LEAVE_EMPTY), engine::QuestionAnswer::other("9")]);
        assert_eq!(wrong, Err((1, "It must be 5 or less.".into())));
    }

    #[test]
    fn skipping_an_optional_field_keeps_the_rest_and_skipping_a_needed_one_declines() {
        let req = form(vec![
            field("name", engine::FieldKind::Text, true),
            field("note", engine::FieldKind::Text, false),
        ]);
        let declined = engine::QuestionAnswer::Declined;
        assert_eq!(
            answer(&req, &[engine::QuestionAnswer::other("web"), declined.clone()]),
            Ok(engine::ElicitationAnswer::Accept(vec![(
                "name".into(),
                engine::ElicitationValue::Text("web".into())
            )]))
        );
        assert_eq!(
            answer(&req, &[declined.clone(), engine::QuestionAnswer::other("hi")]),
            Ok(engine::ElicitationAnswer::Decline)
        );
        assert_eq!(
            answer(&req, &[declined.clone(), declined]),
            Ok(engine::ElicitationAnswer::Decline)
        );
        assert_eq!(
            answer(&req, &[engine::QuestionAnswer::NobodyThere]),
            Ok(engine::ElicitationAnswer::Cancel)
        );
    }

    #[test]
    fn a_link_is_one_button_and_a_form_the_card_cannot_show_says_why() {
        let mut req = form(vec![]);
        req.kind = engine::ElicitationKind::Url("https://example.com/login".into());
        let Ok(card) = card(&req) else {
            panic!("a link has a card")
        };
        assert!(card.questions[0].text.contains("https://example.com/login"));
        assert_eq!(labels(&card.questions[0]), [DONE_OPENING]);
        assert_eq!(
            answer(&req, &[picked(DONE_OPENING)]),
            Ok(engine::ElicitationAnswer::Accept(vec![]))
        );
        req.kind = engine::ElicitationKind::Unsupported(
            "The field ticket uses an unsupported schema".into(),
        );
        let why = super::card(&req).err().unwrap_or_default();
        assert_eq!(
            cannot_show("deploy", &why),
            "deploy sent a form Turnout can't show (the field ticket uses an unsupported schema), so it was cancelled."
        );
        assert_eq!(
            gave_up("deploy", "It must be 5 or less.", 3),
            "deploy's form was cancelled: an answer still didn't fit after 3 tries (It must be 5 or less)."
        );
    }
}
