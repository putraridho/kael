//! A Kael program that another service's turn starts, in a process of its own: it changes its
//! environment.

use kael_shared::infrastructure::{env_file, service_turn};

#[test]
fn a_program_of_kaels_leaves_the_services_turn_that_started_it() {
    let relay = "http://127.0.0.1:1";
    let home = kael_testkit::temp_folder::Dir::new();
    for (name, value) in [("HOME", home.path().to_str().unwrap()), ("ANTHROPIC_BASE_URL", relay), ("ANTHROPIC_API_KEY", "a-turns-token"), ("OF_THE_PERSON", "stays")] {
        std::env::set_var(name, value);
    }
    std::env::set_var(service_turn::TURN_VAR, service_turn::mark(relay, ["ANTHROPIC_BASE_URL", "ANTHROPIC_API_KEY"]));
    env_file::apply_kael_names();
    for gone in [service_turn::TURN_VAR, "ANTHROPIC_BASE_URL", "ANTHROPIC_API_KEY"] {
        assert_eq!(std::env::var(gone).ok(), None, "{gone}");
    }
    assert_eq!(std::env::var("OF_THE_PERSON").as_deref(), Ok("stays"));
}
