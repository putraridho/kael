//! An MCP server's request for information (an elicitation) shown as the question card: each
//! field of a form is one question, a link to open is one question with one button. The
//! person's picks go back as the form's typed values.

use kael_embed as engine;

use crate::domain::asks::{Choice, Question};

/// The choice that leaves an optional field empty.
pub const LEAVE_EMPTY: &str = "Leave empty";
/// The choices of a yes-or-no field.
pub const YES: &str = "Yes";
pub const NO: &str = "No";
/// The one choice of a link to open, or of a form with no fields.
pub const DONE_OPENING: &str = "I've opened it";
pub const SEND: &str = "Send";

/// What the card shows for a request: the server's message and the questions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormCard {
    pub note: String,
    pub questions: Vec<Question>,
}

/// The card for `req`, or `None` for a request the card cannot show (it is cancelled).
pub fn card(req: &engine::ElicitationRequest) -> Option<FormCard> {
    let one = |text: String, label: &str| Question {
        header: String::new(),
        text,
        choices: vec![choice(label, "")],
        multi: false,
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
        engine::ElicitationKind::Unsupported(_) => return None,
    };
    Some(FormCard {
        note: req.message.clone(),
        questions,
    })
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
    let label = if field.title.trim().is_empty() {
        &field.name
    } else {
        &field.title
    };
    let text = if field.description.trim().is_empty() {
        label.clone()
    } else {
        format!("{label}: {}", field.description.trim())
    };
    let default = field.default.trim();
    let mark = |value: &str| if value == default { "Default" } else { "" };
    let mut choices: Vec<Choice> = match &field.kind {
        engine::FieldKind::Choice(values) => values.iter().map(|v| choice(v, mark(v))).collect(),
        engine::FieldKind::LabeledChoice(items) => {
            items.iter().map(|c| choice(&c.label, mark(&c.value))).collect()
        }
        engine::FieldKind::MultiChoice { choices, .. } => {
            choices.iter().map(|c| choice(&c.label, mark(&c.value))).collect()
        }
        engine::FieldKind::Boolean => {
            let on = matches!(default.to_ascii_lowercase().as_str(), "true" | "yes");
            let off = matches!(default.to_ascii_lowercase().as_str(), "false" | "no");
            vec![
                choice(YES, if on { "Default" } else { "" }),
                choice(NO, if off { "Default" } else { "" }),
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
    Question {
        header: label.clone(),
        text,
        choices,
        multi: false,
    }
}

/// The server's answer from the person's `answers` (one per question): declined when they
/// skipped, the typed values otherwise. `Err` names the field whose answer does not fit, so the
/// card can ask again.
pub fn answer(
    req: &engine::ElicitationRequest,
    answers: &[engine::QuestionAnswer],
) -> Result<engine::ElicitationAnswer, String> {
    if answers
        .iter()
        .any(|a| matches!(a, engine::QuestionAnswer::NobodyThere))
    {
        return Ok(engine::ElicitationAnswer::Cancel);
    }
    if answers.is_empty()
        || answers
            .iter()
            .any(|a| matches!(a, engine::QuestionAnswer::Declined))
    {
        return Ok(engine::ElicitationAnswer::Decline);
    }
    let engine::ElicitationKind::Form(fields) = &req.kind else {
        return Ok(engine::ElicitationAnswer::Accept(Vec::new()));
    };
    let mut values = Vec::new();
    for (field, answer) in fields.iter().zip(answers) {
        let engine::QuestionAnswer::Picked { labels, other } = answer else {
            return Ok(engine::ElicitationAnswer::Decline);
        };
        let typed = other.as_deref().map(str::trim).filter(|t| !t.is_empty());
        let picked = labels.first().map(String::as_str);
        let text = match (typed, picked) {
            (Some(typed), _) => typed.to_owned(),
            (None, Some(LEAVE_EMPTY)) | (None, None) => String::new(),
            (None, Some(YES)) if field.kind == engine::FieldKind::Boolean => "true".into(),
            (None, Some(NO)) if field.kind == engine::FieldKind::Boolean => "false".into(),
            (None, Some(label)) => label.to_owned(),
        };
        let name = if field.title.trim().is_empty() {
            &field.name
        } else {
            &field.title
        };
        match field.parse(&text) {
            Ok(Some(value)) => values.push((field.name.clone(), value)),
            Ok(None) => {}
            Err(problem) => return Err(format!("{name}: {problem}.")),
        }
    }
    Ok(engine::ElicitationAnswer::Accept(values))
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
    fn each_field_is_a_question_with_the_choices_it_takes() {
        let mut region = field(
            "region",
            engine::FieldKind::Choice(vec!["eu".into(), "us".into()]),
            true,
        );
        region.title = "Region".into();
        region.default = "us".into();
        let mut replicas = field("replicas", engine::FieldKind::Integer, false);
        replicas.description = "How many copies".into();
        let Some(card) = card(&form(vec![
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
    fn an_answer_that_does_not_fit_names_the_field_and_skipping_declines() {
        let mut replicas = field("replicas", engine::FieldKind::Integer, true);
        replicas.title = "Copies".into();
        let req = form(vec![replicas]);
        let wrong = answer(&req, &[engine::QuestionAnswer::other("three")]);
        assert_eq!(wrong, Err("Copies: Enter a whole number.".into()));
        assert_eq!(
            answer(&req, &[engine::QuestionAnswer::Declined]),
            Ok(engine::ElicitationAnswer::Decline)
        );
    }

    #[test]
    fn a_link_is_one_button_and_a_form_the_card_cannot_show_is_cancelled() {
        let mut req = form(vec![]);
        req.kind = engine::ElicitationKind::Url("https://example.com/login".into());
        let Some(card) = card(&req) else {
            panic!("a link has a card")
        };
        assert!(card.questions[0].text.contains("https://example.com/login"));
        assert_eq!(labels(&card.questions[0]), [DONE_OPENING]);
        assert_eq!(
            answer(&req, &[picked(DONE_OPENING)]),
            Ok(engine::ElicitationAnswer::Accept(vec![]))
        );
        req.kind = engine::ElicitationKind::Unsupported("array".into());
        assert!(super::card(&req).is_none());
    }
}
