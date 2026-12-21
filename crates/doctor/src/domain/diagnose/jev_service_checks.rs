//! The Jev key and whether Jev answers.

use super::{check, steps, Check, Inputs, Severity};

pub(super) fn jev_key_check(present: bool, env_path: &str) -> Check {
    if present {
        check("jev-key", "Jev key found", Severity::Ok, "Routing can ask Jev which model fits each task.", Vec::new())
    } else {
        check(
            "jev-key",
            "Jev key not set",
            Severity::Info,
            "Without Jev, local keyword rules judge each request on this machine: a lookup goes to the cheapest good-enough model, a change to the everyday one, a long failure report or review to the top one, a short follow-up stays put. Jev judges more precisely.",
            vec![format!("Run `kael key` to add one (it checks the key with Jev first), or add JEV_API_KEY=... to {env_path}")],
        )
    }
}

/// Left out when the key is missing (nothing to test) or the ping was not run.
pub(super) fn jev_reachable_check(inputs: &Inputs) -> Option<Check> {
    if !inputs.jev_key_present {
        return None;
    }
    Some(match inputs.jev_reachable? {
        true => {
            let detail = match &inputs.jev_model {
                Some(model) => format!("A test request to {model} was answered. JEV_MODEL picks another Jev model."),
                None => "A test request was answered.".to_string(),
            };
            check("jev-reachable", "Jev is reachable", Severity::Ok, detail, Vec::new())
        }
        false => check(
            "jev-reachable",
            "Jev did not answer",
            Severity::Warn,
            "A tiny test request failed or took longer than 3 seconds.",
            steps(&["Check your network connection", "Check that the key in JEV_API_KEY is valid and not expired"]),
        ),
    })
}
