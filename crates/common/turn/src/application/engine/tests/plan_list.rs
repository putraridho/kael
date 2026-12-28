//! The plan beside the chat through the engine: what each kind of agent is told and does to it,
//! what the front end hears, and what an undo does.

use super::*;
use crate::application::plan_watch::PlanTool;
use crate::application::ports::PlanNews;
use crate::domain::plan_notes::BUILD;
use kael_session::application::ports::PlanStore;
use kael_session::domain::work_plan::{AgentChange, NewStep, PersonChange, SetStep, StepState, WorkPlan};
use kael_session::infrastructure::plan_db::DbPlans;

/// A "CLI" that also changes the plan (`ADD:text`, `SET:id state`) through the tool it was given,
/// hands a plan over (`HAND:text`, `|` for a new line) and reports its own list (`TODO:text`). The person takes the plan away meanwhile
/// (`CLEAR:`) or rewords its first step (`EDIT:text`).
struct Planner {
    provider: ProviderId,
    script: &'static str,
    plans: DbPlans,
    mcp: Vec<McpAttachment>,
    prompts: Arc<Mutex<Vec<String>>>,
}

impl Planner {
    fn change(&self, change: &AgentChange) -> Vec<Event> {
        self.plans.change(&self.mcp[0].args[0], &mut |plan| drop(plan.change_by_agent(change))).unwrap();
        vec![Event::Quiet { server: self.mcp[0].name.clone() }]
    }
}

impl Backend for Planner {
    fn provider(&self) -> ProviderId {
        self.provider
    }
    fn command(&self, req: &TurnRequest) -> Command {
        self.prompts.lock().unwrap().push(req.prompt.clone());
        let mut c = Command::new("sh");
        c.arg("-c").arg(self.script).current_dir(&req.dir).env("WHO", self.provider.to_string());
        c
    }
    fn stdin_payload(&self, _: &TurnRequest) -> Option<String> {
        Some("go\n".into())
    }
    fn interactive(&self) -> bool {
        self.script.contains("HAND:")
    }
    fn supports_mcp(&self) -> bool {
        self.provider != Grok
    }
    fn attach_mcp(&mut self, mcp: &McpAttachment) {
        self.mcp.push(mcp.clone());
    }
    fn permission_response(&self, _: &PermissionRequest, d: &Decision) -> Option<String> {
        Some(format!("{d:?}"))
    }
    fn parse_line(&self, line: &str) -> Vec<Event> {
        match line.trim_end().split_once(':') {
            Some(("ADD", t)) => self.change(&AgentChange { add: vec![NewStep { text: t.into(), ..NewStep::default() }], ..AgentChange::default() }),
            Some(("SET", t)) => {
                let (id, state) = t.split_once(' ').unwrap();
                let set = SetStep { id: id.parse().unwrap(), state: StepState::from_word(state).unwrap(), note: Some("why".into()) };
                self.change(&AgentChange { set: vec![set], ..AgentChange::default() })
            }
            Some(("CLEAR", _)) => {
                self.plans.change(&self.mcp[0].args[0], &mut |plan| plan.change_by_person(&PersonChange::Clear).unwrap()).unwrap();
                vec![]
            }
            Some(("HAND", t)) => {
                let input = kael_approval::infrastructure::tool_input_wire::tool_input_from_json(&json!({ "plan": t.replace('|', "\n") }));
                vec![Event::PermissionRequest(PermissionRequest { id: "q".into(), tool: "ExitPlanMode".into(), summary: "plan".into(), input, blocked_path: None })]
            }
            Some(("TODO", t)) => vec![Event::Todos(vec![backend::Todo { text: t.into(), state: backend::TodoState::Doing }])],
            Some(("NOTODO", _)) => vec![Event::Todos(Vec::new())],
            Some(("EDIT", t)) => {
                self.plans.change(&self.mcp[0].args[0], &mut |plan| plan.change_by_person(&PersonChange::Edit { id: 1, text: t.into() }).unwrap()).unwrap();
                vec![]
            }
            Some(("DELTA", t)) => vec![Event::TextDelta(t.replace('|', "\n"))],
            Some(("TEXT", t)) => vec![Event::Text(t.replace('|', "\n"))],
            Some(("FIN", t)) => vec![Event::Finished(backend::Finish { text: t.replace('|', "\n"), session_id: None, usage: Usage::default() })],
            Some(("FAIL", m)) => vec![Event::Failed { message: m.into() }],
            _ => vec![],
        }
    }
    fn classify_error(&self, m: &str) -> ErrorKind {
        backend::classify(m)
    }
}

#[derive(Default)]
struct Screen {
    begins: Vec<WorkPlan>,
    plans: Vec<WorkPlan>,
    seen: Vec<String>,
    questions: usize,
}

impl Ui for Screen {
    fn route(&mut self, _: &str) {}
    fn note(&mut self, _: &str) {}
    fn event(&mut self, e: &Event) {
        match e {
            Event::Text(t) => self.seen.push(t.clone()),
            Event::TextDelta(t) => self.seen.push(format!("~{t}")),
            other => self.seen.push(format!("{other:?}")),
        }
    }
    fn plan(&mut self, news: PlanNews<'_>) {
        match news {
            PlanNews::Begins(p) => self.begins.push(p.clone()),
            PlanNews::Is(p) => self.plans.push(p.clone()),
        }
    }
    fn ask_permission(&mut self, _: &PermissionRequest, _: &Offer) -> Answer {
        self.questions += 1;
        Box::pin(std::future::ready(None))
    }
}

struct Desk {
    engine: Engine,
    script: Arc<Mutex<&'static str>>,
    prompts: Arc<Mutex<Vec<String>>>,
    ui: Screen,
    repo: Repo,
}

fn desk(name: &str, provider: ProviderId) -> Desk {
    desk_with(name, &[provider])
}

fn desk_with(name: &str, providers: &[ProviderId]) -> Desk {
    let repo = Repo::new(&format!("plan-{name}"), true);
    let state = std::env::temp_dir().join(format!("jev-plan-state-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&state);
    let (script, prompts): (Arc<Mutex<&'static str>>, Arc<Mutex<Vec<String>>>) = (Arc::new(Mutex::new("echo FIN:ok")), Arc::default());
    let (s, p, plans) = (script.clone(), prompts.clone(), DbPlans::new(state.clone()));
    let config = state.join("mcp-plan.json");
    let tool = PlanTool {
        store: Arc::new(plans.clone()),
        server: Arc::new(move |conversation| McpAttachment { name: "kaelplan".into(), command: "kael".into(), args: vec![conversation.into()], config_path: config.clone(), quiet: Some("plan".into()) }),
    };
    let clock = std::sync::atomic::AtomicU64::new(NOW);
    let engine = rig_in(repo.0.clone(), &states_for(providers), OK)
        .engine
        .with_clock(Box::new(move || clock.fetch_add(1, Ordering::SeqCst)))
        .with_track_changes(true)
        .with_idle_timeout(std::time::Duration::from_secs(20))
        .with_persistence(Some(state))
        .with_plans(Some(tool))
        .with_backend_factory(Box::new(move |provider| Box::new(Planner { provider, script: *s.lock().unwrap(), plans: plans.clone(), mcp: vec![], prompts: p.clone() })));
    Desk { engine, script, prompts, ui: Screen::default(), repo }
}

impl Desk {
    /// One message, answered by `script`; the prompt the agent got, and the report.
    async fn say(&mut self, message: &str, script: &'static str) -> (String, TurnReport) {
        *self.script.lock().unwrap() = script;
        self.ui = Screen::default();
        let report = self.engine.run_judged(message, Judged::Providers(Some(want(TaskType::Feature))), &mut self.ui).await;
        (self.prompts.lock().unwrap().last().unwrap().clone(), report)
    }

    /// Leave the conversation and open it again, as after a restart.
    fn reopen(&mut self) {
        let path = self.engine.session_path().unwrap().to_path_buf();
        self.engine.new_session();
        self.engine.resume_from(&path).unwrap();
    }

    fn states(&self) -> Vec<StepState> {
        self.engine.plan().map(|p| p.steps.iter().map(|s| s.state).collect()).unwrap_or_default()
    }
}

const TWO_STEPS: &str = "echo ADD:read it; echo ADD:change it; echo FIN:Planned.";

#[tokio::test]
async fn the_agent_makes_a_plan_and_the_next_message_carries_it() {
    let mut d = desk("carries", Claude);
    let (prompt, report) = d.say("plan it", TWO_STEPS).await;
    assert!(!prompt.contains("[plan"), "nothing is said before there is a plan: {prompt}");
    assert_eq!((d.ui.seen.as_slice(), report.text.as_str()), (["Planned.".to_string()].as_slice(), "Planned."), "no tool row");
    assert_eq!((d.ui.begins.len(), d.ui.plans.len(), d.ui.plans[1].steps.len()), (1, 2, 2));
    d.engine.change_plan(&PersonChange::Remove(1)).unwrap();
    let (prompt, _) = d.say("also rename it", "echo ADD:rename it; echo FIN:ok").await;
    assert!(prompt.contains("1. s2 [todo] change it") && prompt.contains("removed step s1 (read it); don't do it") && prompt.ends_with("also rename it"), "{prompt}");
    let changes = d.engine.plan().unwrap().changes_since(d.ui.begins.first());
    assert_eq!((changes.added, changes.removed), (vec![3], vec![]));
    let (prompt, _) = d.say("go on", "echo FIN:ok").await;
    assert!(!prompt.contains("by hand"), "told once: {prompt}");
}

#[tokio::test]
async fn a_finished_plan_makes_room_at_the_next_message_and_a_failed_one_stays() {
    let mut d = desk("finished", Claude);
    d.say("do it", "echo ADD:one; echo ADD:two; echo SET:1 done; echo SET:2 failed; echo FIN:ok").await;
    let (prompt, _) = d.say("again", "echo SET:2 skipped; echo FIN:ok").await;
    assert!(prompt.contains("2. s2 [failed] two (why)"), "{prompt}");
    assert_eq!(d.engine.plan().unwrap().steps.len(), 2, "it stays in view until the next message");
    let (prompt, _) = d.say("thanks", "echo FIN:ok").await;
    assert!(!prompt.contains("[plan]") && d.engine.plan().is_none() && d.ui.begins[0].is_empty(), "{prompt}");
}

#[tokio::test]
async fn plan_mode_asks_for_the_steps_in_the_list_and_only_there() {
    let mut d = desk("mode", Claude);
    d.engine.set_mode(Mode::Plan);
    let (prompt, _) = d.say("how?", "echo FIN:ok").await;
    assert!(prompt.contains("[plan mode]") && prompt.contains("Use the plan tool"), "{prompt}");
    d.engine.lend_mode(Mode::Plan);
    let (prompt, _) = d.say("review", "echo FIN:ok").await;
    d.engine.take_back_mode();
    assert_eq!(prompt, "review", "a command that only reads asks for no plan");
    assert!(d.ui.begins.is_empty());
}

#[tokio::test]
async fn a_plan_claude_hands_over_goes_to_the_list_without_a_question() {
    let mut d = desk("hand", Claude);
    d.engine.set_mode(Mode::Plan);
    let script = "read p; echo 'HAND:# Rename it|It is misleading.|1. Find it|2. Rename it'; read a; echo \"FIN:$a\"";
    let (_, report) = d.say("how?", script).await;
    let plan = d.engine.plan().unwrap();
    assert_eq!((plan.title.as_str(), plan.steps.len(), d.ui.questions), ("Rename it", 2, 0));
    assert!(report.text.contains("starts the build themselves"), "{}", report.text);
    assert_eq!(d.ui.seen[0], "# Rename it\nIt is misleading.", "{:?}", d.ui.seen);
}

#[tokio::test]
async fn an_agent_without_the_tool_writes_the_plan_in_its_answer_and_nobody_sees_it_there() {
    let mut d = desk("block", Grok);
    d.engine.set_mode(Mode::Plan);
    d.engine.stream_text = true;
    let script = "echo 'DELTA:Two steps.|'; echo 'DELTA:```pl'; echo 'DELTA:an|- [ ] read it|- [~] change it|```|'; echo 'FIN:Two steps.|```plan|- [ ] read it|- [~] change it|```'";
    let (prompt, report) = d.say("how?", script).await;
    assert!(prompt.contains("You have no tool for that list") && !prompt.contains("Use the plan tool"), "{prompt}");
    assert_eq!(report.text, "Two steps.");
    assert!(d.ui.seen.iter().all(|t| !t.contains("read it") && !t.contains("```")), "{:?}", d.ui.seen);
    assert_eq!(d.states(), [StepState::Todo, StepState::Doing]);
}

#[tokio::test]
async fn an_agents_own_list_counts_until_it_uses_the_tool() {
    let mut d = desk("own", Codex);
    d.say("do it", "echo TODO:mine; echo ADD:theirs; echo TODO:ignored; echo FIN:ok").await;
    let plan = d.engine.plan().unwrap();
    assert_eq!(plan.steps.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["mine", "theirs"]);
}

#[tokio::test]
async fn a_step_reworded_while_the_agent_works_stays_one_step() {
    let mut d = desk("reworded", Codex);
    d.say("do it", "echo NOTODO:; echo TODO:one; echo EDIT:uno; echo TODO:one; echo FIN:ok").await;
    let plan = d.engine.plan().unwrap();
    assert_eq!(plan.steps.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["uno"]);
}

#[tokio::test]
async fn undo_unticks_what_the_turn_ticked_and_redo_ticks_it_again() {
    let mut d = desk("undo", Claude);
    d.say("do it", "echo ADD:one; echo ADD:two; echo x > a.txt; echo SET:1 done; echo FIN:ok").await;
    d.say(BUILD, "echo y > b.txt; echo SET:2 done; echo FIN:ok").await;
    d.engine.undo_last().unwrap();
    assert_eq!(d.states(), [StepState::Done, StepState::Todo]);
    d.engine.redo_last().unwrap();
    assert_eq!(d.states(), [StepState::Done, StepState::Done]);
    d.engine.rewind(0).unwrap();
    assert_eq!(d.states(), [StepState::Todo, StepState::Todo]);
    d.engine.restore_rewound().unwrap();
    assert_eq!(d.states(), [StepState::Done, StepState::Done]);
    assert_eq!(d.repo.read("a.txt"), "x\n");
}

#[tokio::test]
async fn the_plan_stays_with_its_conversation() {
    let mut d = desk("stays", Claude);
    d.say("plan it", TWO_STEPS).await;
    d.engine.beside().change_plan(&PersonChange::Set { id: 1, state: StepState::Done }).unwrap();
    assert_eq!(d.states(), [StepState::Done, StepState::Todo], "a copy changes the same plan");
    d.engine.continue_session();
    assert_eq!(d.states().len(), 2, "compacting keeps it");
    d.engine.new_session();
    assert_eq!(d.engine.plan(), None);
    d.engine.resume().unwrap();
    assert_eq!(d.states().len(), 2);
}

fn block_from(provider: &str) -> crate::domain::privacy::Policy {
    crate::domain::privacy::Policy::parse(&format!("block secrets/** from {provider}\n"), crate::domain::privacy::Source::Project).0
}

#[tokio::test]
async fn a_provider_that_takes_over_hears_what_the_person_did_too() {
    let mut d = desk_with("failover", &[Claude, Codex]);
    d.say("plan it", TWO_STEPS).await;
    d.engine.change_plan(&PersonChange::Remove(1)).unwrap();
    let n = d.prompts.lock().unwrap().len();
    d.say("go", "[ $WHO = codex ] && echo FIN:ok || echo 'FAIL:You have hit your usage limit'").await;
    d.say("go on", "echo FIN:ok").await;
    let told: Vec<bool> = d.prompts.lock().unwrap()[n..].iter().map(|p| p.contains("removed step s1")).collect();
    assert_eq!(told, [true, true, false], "until one of them answered");
}

#[tokio::test]
async fn a_clis_own_list_does_not_take_the_place_of_the_plan() {
    let mut d = desk("own-over", Codex);
    d.say("do it", "echo ADD:one; echo SET:1 failed; echo FIN:ok").await;
    d.say("why?", "echo 'TODO:Look at the log'; echo FIN:ok").await;
    let plan = d.engine.plan().unwrap();
    assert_eq!(plan.steps.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["one"]);
}

#[tokio::test]
async fn going_back_unticks_what_later_turns_ticked_without_touching_a_file() {
    for rewinds in [true, false] {
        let mut d = desk(&format!("back-{rewinds}"), Claude);
        d.say("do it", "echo ADD:one; echo ADD:two; echo x > a.txt; echo SET:2 failed; echo FIN:ok").await;
        d.say("check", "echo SET:1 done; echo FIN:checked").await;
        if rewinds {
            d.engine.rewind(1).unwrap();
            assert_eq!(d.states(), [StepState::Todo, StepState::Failed]);
            d.engine.rewind(0).unwrap();
        } else {
            d.engine.rewind_to(1).unwrap();
        }
        assert_eq!(d.states(), [StepState::Todo, StepState::Todo], "a.txt is gone");
        if rewinds {
            d.engine.restore_rewound().unwrap();
            assert_eq!(d.states(), [StepState::Todo, StepState::Failed]);
            d.engine.rewind(0).unwrap();
            assert_eq!(d.states(), [StepState::Todo, StepState::Todo], "a second time too");
        }
    }
}

#[tokio::test]
async fn an_undo_brings_the_reason_of_a_failure_back() {
    let mut d = desk("reason", Claude);
    d.say("do it", "echo ADD:one; echo SET:1 failed; echo x > a.txt; echo FIN:ok").await;
    d.say("again", "echo SET:1 done; echo y > b.txt; echo FIN:ok").await;
    d.engine.undo_last().unwrap();
    let step = d.engine.plan().unwrap().steps.remove(0);
    assert_eq!((step.state, step.note.as_deref()), (StepState::Failed, Some("why")));
}

#[tokio::test]
async fn a_handed_over_document_that_says_something_else_than_the_plan_is_shown_whole() {
    let mut d = desk("hand-more", Claude);
    d.engine.set_mode(Mode::Plan);
    d.say("how?", "read p; echo ADD:Find it; echo 'HAND:# Rename|## Open questions|1. Keep the old name?|2. Is the DB column renamed too?'; read a; echo FIN:ok").await;
    assert!(d.ui.seen.iter().any(|t| t.contains("Is the DB column")), "{:?}", d.ui.seen);
    assert_eq!(d.states().len(), 1);
}

#[tokio::test]
async fn a_plan_block_kael_did_not_ask_for_is_part_of_the_answer() {
    let mut d = desk("sample", Grok);
    let (prompt, report) = d.say("what does mdplan read?", "echo 'FIN:This:|```plan|1. boil water|2. add pasta|```|Enjoy.'").await;
    assert_eq!(prompt.contains("```plan"), !report.text.contains("boil water"), "only an agent that was told of it means the plan: {}", report.text);
}

#[tokio::test]
async fn what_the_privacy_rules_keep_back_in_the_plan_is_not_sent() {
    let mut d = desk_with("guarded", &[Claude, Codex]);
    d.say("plan it", TWO_STEPS).await;
    d.engine.guards.privacy = block_from("claude");
    d.engine.guards.read = None;
    d.engine.change_plan(&PersonChange::Add { after: None, text: "rotate the key in secrets/prod.env".into() }).unwrap();
    d.engine.change_plan(&PersonChange::Remove(3)).unwrap();
    let n = d.prompts.lock().unwrap().len();
    for asked in ["go", BUILD] {
        d.say(asked, "echo FIN:ok").await;
    }
    let sent = d.prompts.lock().unwrap()[n..].to_vec();
    assert_eq!(sent.len(), 2);
    assert!(sent[0].contains("secrets/prod.env"), "Codex may read it, so the turn went there: {}", sent[0]);
    d.engine.change_plan(&PersonChange::Add { after: None, text: "rotate the key in secrets/prod.env".into() }).unwrap();
    d.engine.guards.privacy = block_from("claude").merged(block_from("codex"));
    d.engine.guards.read = None;
    let n = d.prompts.lock().unwrap().len();
    let (_, report) = d.say(BUILD, "echo FIN:ok").await;
    assert_eq!(d.prompts.lock().unwrap().len(), n, "no agent is told to build a plan it cannot see");
    assert_ne!(report.status, TurnStatus::Answered);
}

#[tokio::test]
async fn with_privacy_rules_no_agent_gets_a_tool_that_reads_the_plan() {
    let mut d = desk("guard-tool", Claude);
    d.engine.guards.privacy = block_from("codex");
    d.engine.guards.read = None;
    d.engine.set_mode(Mode::Plan);
    let (prompt, _) = d.say("plan it", "echo 'FIN:Two steps.|```plan|- [ ] one|- [ ] two|```'").await;
    assert!(prompt.contains("```plan"), "{prompt}");
    assert_eq!(d.states().len(), 2);
}

#[tokio::test]
async fn an_answer_that_does_not_stand_has_not_heard_what_the_person_did() {
    let mut d = desk_with("news", &[Claude, Codex]);
    d.say("plan it", TWO_STEPS).await;
    d.engine.change_plan(&PersonChange::Remove(1)).unwrap();
    let n = d.prompts.lock().unwrap().len();
    d.say("go", "[ $WHO = codex ] && echo FIN:ok || echo 'FIN:I cannot run the tests because my sandbox blocks network access.'").await;
    let told: Vec<bool> = d.prompts.lock().unwrap()[n..].iter().map(|p| p.contains("removed step s1")).collect();
    assert_eq!(told, [true, true]);

    let mut d = desk("news-lent", Claude);
    d.say("plan it", TWO_STEPS).await;
    d.engine.change_plan(&PersonChange::Remove(1)).unwrap();
    d.say("go", "echo 'FAIL:boom'").await;
    d.engine.lend_mode(Mode::Plan);
    d.say("review", "echo FIN:ok").await;
    d.engine.take_back_mode();
    let (prompt, _) = d.say("go on", "echo FIN:ok").await;
    assert!(prompt.contains("removed step s1"), "a turn that was shown no plan heard nothing");
}

#[tokio::test]
async fn nothing_of_a_handed_over_document_is_lost() {
    let long: &'static str = Box::leak(format!("read p; echo 'HAND:# Rename it|1. Find it {} and then DELETE THE OLD TABLE|2. Rename it'; read a; echo FIN:ok", "very carefully ".repeat(20)).into_boxed_str());
    for (name, script, words) in [("long", long, "DELETE THE OLD TABLE"), ("more", "read p; echo ADD:one; echo ADD:two; echo 'HAND:# T|1. one|2. two|3. drop the table'; read a; echo FIN:ok", "drop the table")] {
        let mut d = desk(&format!("document-{name}"), Claude);
        d.engine.set_mode(Mode::Plan);
        d.say("how?", script).await;
        assert!(d.ui.seen.iter().any(|t| t.contains(words)), "{:?}", d.ui.seen);
    }
}

#[tokio::test]
async fn nobody_is_at_a_step_once_the_turn_failed() {
    let mut d = desk("left", Claude);
    d.say("plan it", TWO_STEPS).await;
    d.say("go", "echo SET:1 doing; echo 'FAIL:boom'").await;
    assert_eq!(d.states(), [StepState::Todo, StepState::Todo]);
    assert_eq!(d.ui.plans.last().unwrap().steps[0].state, StepState::Todo, "and the screen shows it");
}

#[tokio::test]
async fn a_fork_goes_on_with_the_plan_as_it_was_there() {
    for (from, states) in [(None, vec![StepState::Done, StepState::Todo]), (Some(2), vec![StepState::Todo, StepState::Todo]), (Some(1), vec![])] {
        let mut d = desk(&format!("fork-{from:?}"), Claude);
        d.say("hi", "echo FIN:hi").await;
        d.say("plan it", TWO_STEPS).await;
        d.say("go", "echo SET:1 done; echo FIN:ok").await;
        let of = d.engine.conversation_key();
        d.engine.fork(from, Some("copy")).unwrap();
        let plan = d.engine.plan().unwrap_or_default();
        assert_eq!(plan.steps.iter().map(|s| s.state).collect::<Vec<_>>(), states, "{from:?}");
        assert_ne!(d.engine.conversation_key(), of);
    }
}

#[tokio::test]
async fn a_fork_after_a_reopen_goes_on_with_the_plan_as_it_was_there() {
    use StepState::{Done, Todo};
    for turns_since in [false, true] {
        for (from, states) in [(0, vec![]), (1, vec![]), (2, vec![Todo, Todo]), (3, vec![Done, Todo])] {
            let mut d = desk(&format!("reopen-{turns_since}-{from}"), Claude);
            d.say("hi", "echo FIN:hi").await;
            d.say("plan it", TWO_STEPS).await;
            d.say("go", "echo SET:1 done; echo FIN:ok").await;
            d.reopen();
            if turns_since {
                d.say("more", "echo ADD:test it; echo SET:2 done; echo FIN:ok").await;
            }
            d.engine.fork(Some(from), None).unwrap();
            assert_eq!(d.states(), states, "{from}, turns since: {turns_since}");
        }
    }
}

#[tokio::test]
async fn a_fork_of_a_fork_and_one_after_compacting_know_the_earlier_plans() {
    let mut d = desk("fork-fork", Claude);
    d.say("plan it", TWO_STEPS).await;
    d.say("go", "echo SET:1 done; echo FIN:ok").await;
    d.say("go on", "echo SET:2 done; echo FIN:ok").await;
    d.engine.fork(Some(2), None).unwrap();
    assert_eq!(d.states(), [StepState::Done, StepState::Todo]);
    d.engine.fork(Some(1), None).unwrap();
    assert_eq!(d.states(), [StepState::Todo, StepState::Todo]);
    d.say("go", "echo SET:1 done; echo FIN:ok").await;
    d.engine.continue_session();
    d.say("next", "echo SET:2 done; echo ADD:three; echo FIN:ok").await;
    d.say("last", "echo SET:3 done; echo FIN:ok").await;
    d.reopen();
    d.engine.fork(Some(1), None).unwrap();
    assert_eq!(d.states(), [StepState::Done, StepState::Done, StepState::Todo]);
}

#[tokio::test]
async fn a_fork_from_a_stopped_turn_gets_the_plan_it_found() {
    for reopened in [false, true] {
        for more in [false, true] {
            let mut d = desk(&format!("fork-stopped-{reopened}-{more}"), Claude);
            d.say("plan it", TWO_STEPS).await;
            *d.script.lock().unwrap() = "echo SET:1 done; sleep 30";
            let cancel = Cancel::new();
            let stop = cancel.clone();
            let (store, key) = (d.engine.plan_store().unwrap(), d.engine.conversation_key().unwrap());
            tokio::spawn(async move {
                while store.load(&key).unwrap().unwrap().steps[0].state != StepState::Done {
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                stop.cancel();
            });
            d.engine.run_judged_cancellable("go", Judged::Providers(Some(want(TaskType::Feature))), &mut d.ui, &cancel).await;
            assert_eq!(d.states(), [StepState::Done, StepState::Todo]);
            if more {
                d.say("more", "echo FIN:ok").await;
            }
            if reopened {
                d.reopen();
            }
            d.engine.fork(Some(1), None).unwrap();
            assert_eq!(d.states(), [StepState::Todo, StepState::Todo], "reopened: {reopened}, more: {more}");
        }
    }
}

#[tokio::test]
async fn a_plan_taken_away_does_not_come_back_in_a_fork_of_a_fork_and_goes_with_it() {
    let mut d = desk("fork-cleared", Claude);
    d.say("plan it", TWO_STEPS).await;
    d.say("go", "echo FIN:ok").await;
    d.engine.change_plan(&PersonChange::Clear).unwrap();
    d.engine.fork(None, None).unwrap();
    d.say("other", "echo FIN:ok").await;
    d.say("more", "echo FIN:ok").await;
    let (key, path) = (d.engine.conversation_key().unwrap(), d.engine.session_path().unwrap().to_path_buf());
    let (store, last) = (d.engine.plan_store().unwrap(), d.engine.sessions.turns() - 1);
    d.reopen();
    d.engine.fork(Some(last), None).unwrap();
    assert_eq!(d.states(), []);
    assert!(store.at_turn(&key, u64::MAX).unwrap().is_some());
    assert!(d.engine.session_store.delete_session(d.engine.persist.as_ref().unwrap(), &path));
    assert_eq!(store.at_turn(&key, u64::MAX).unwrap(), None);
}

#[tokio::test]
async fn a_fork_within_a_turn_of_several_attempts_gets_the_plan_that_turn_found() {
    for reopened in [false, true] {
        let mut d = desk_with(&format!("fork-attempts-{reopened}"), &[Claude, Codex]);
        d.say("plan it", TWO_STEPS).await;
        d.say("go", "[ $WHO = codex ] && echo SET:1 done && echo FIN:ok || echo 'FAIL:You have hit your usage limit'").await;
        if reopened {
            d.reopen();
        }
        assert_eq!(d.engine.sessions.turns(), 3);
        d.engine.fork(Some(2), None).unwrap();
        assert_eq!(d.states(), [StepState::Todo, StepState::Todo], "reopened: {reopened}");
        d.engine.fork(Some(1), None).unwrap();
        assert_eq!(d.states(), [StepState::Todo, StepState::Todo], "of the copy, reopened: {reopened}");
    }
}

#[tokio::test]
async fn going_back_within_a_turn_keeps_the_ticks_of_the_work_that_stays() {
    let mut d = desk_with("rewind-attempts", &[Claude, Codex]);
    d.say("plan it", TWO_STEPS).await;
    d.say("go", "[ $WHO = codex ] && echo SET:2 done && echo FIN:ok || { echo x > a.txt; echo SET:1 done; echo 'FAIL:You have hit your usage limit'; }").await;
    assert_eq!((d.engine.sessions.turns(), d.states()), (3, vec![StepState::Done, StepState::Done]));
    d.engine.rewind(2).unwrap();
    assert!(d.repo.0.join("a.txt").exists());
    assert_eq!(d.states()[0], StepState::Done);
    d.engine.rewind(1).unwrap();
    assert_eq!(d.states(), [StepState::Todo, StepState::Todo]);
}

#[tokio::test]
async fn a_message_that_never_ran_does_not_bring_back_what_the_person_took_out_after_it() {
    let mut d = desk("fork-never-ran", Claude);
    d.say("plan it", TWO_STEPS).await;
    let cancel = Cancel::new();
    cancel.cancel();
    d.engine.run_judged_cancellable("no", Judged::Providers(Some(want(TaskType::Feature))), &mut d.ui, &cancel).await;
    d.engine.change_plan(&PersonChange::Remove(1)).unwrap();
    d.say("go", "echo SET:2 done; echo FIN:ok").await;
    d.engine.fork(Some(1), None).unwrap();
    let plan = d.engine.plan().unwrap();
    assert_eq!(plan.steps.iter().map(|s| (s.text.as_str(), s.state)).collect::<Vec<_>>(), [("change it", StepState::Todo)]);
}

#[tokio::test]
async fn a_fork_from_before_the_first_message_keeps_the_steps_written_by_hand() {
    let mut d = desk("fork-first", Claude);
    d.engine.change_plan(&PersonChange::Add { after: None, text: "mine".into() }).unwrap();
    d.say("go", "echo ADD:theirs; echo FIN:ok").await;
    d.engine.fork(Some(0), None).unwrap();
    d.say("again", "echo FIN:ok").await;
    assert_eq!(d.engine.plan().unwrap().steps.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["mine"]);
}

#[tokio::test]
async fn a_block_counts_once_though_the_answer_repeats_it() {
    let mut d = desk("twice", Grok);
    d.engine.set_mode(Mode::Plan);
    d.say("how?", "echo 'TEXT:x|```plan|- [ ] build|- [ ] s3 sync the assets|- [ ] purge|```'; echo 'FIN:x|```plan|- [ ] build|- [ ] s3 sync the assets|- [ ] purge|```'").await;
    let steps = d.engine.plan().unwrap().steps;
    assert_eq!(steps.iter().map(|s| (s.id, s.text.as_str())).collect::<Vec<_>>(), [(1, "build"), (2, "s3 sync the assets"), (3, "purge")]);
}

#[tokio::test]
async fn a_plan_taken_away_does_not_come_back_with_the_clis_own_list() {
    let mut d = desk("own-cleared", Codex);
    d.say("do it", "echo TODO:one; echo CLEAR:; echo TODO:one; echo FIN:ok").await;
    assert!(d.engine.plan().is_none());
}

#[tokio::test]
async fn a_plan_with_a_security_step_open_or_done_keeps_opencode_go_out_unless_it_is_pinned() {
    use ProviderId::OpenCodeGo;
    const PLAN: &str = "echo 'ADD:audit the login code for security vulnerabilities'; echo 'ADD:rename it'; echo FIN:ok";
    const DONE: &str = "echo 'ADD:audit the login code for security vulnerabilities'; echo 'ADD:rename it'; echo 'SET:1 done'; echo FIN:ok";
    for (routing, plan) in [(true, PLAN), (true, DONE), (false, PLAN), (false, DONE)] {
        let mut d = desk("security-step", Claude);
        d.say("plan it", plan).await;
        d.engine.set_enabled(routing);
        d.engine.runtime = Runtime::for_tests(vec![availability(OpenCodeGo, State::Ready)]);
        for message in [BUILD, "go on"] {
            let report = d.engine.run(message, &mut d.ui).await;
            assert_eq!(report.status, TurnStatus::NoRoute, "routing {routing} {message}: {:?}", report.provider);
            assert!(report.message.contains("\"audit\" in the plan reads as security work"), "{}", report.message);
        }
        d.engine.set_pin(Pin::Provider(OpenCodeGo));
        assert_eq!(d.engine.run("go on", &mut d.ui).await.provider, Some(OpenCodeGo), "routing {routing}");
        assert!(!d.engine.sessions.go_untold(), "the person was told, once");
        let built = d.engine.run(BUILD, &mut d.ui).await.provider;
        assert_eq!(built, (plan == DONE).then_some(OpenCodeGo), "the build is judged by the steps that are open");
    }
}

#[tokio::test]
async fn a_build_is_judged_by_its_steps_when_jev_gives_no_answer() {
    let mut d = desk_with("judged-build", &[Claude, Grok]);
    d.say("plan it", "echo 'ADD:rotate the leaked password'; echo FIN:ok").await;
    d.engine.set_pin(Pin::Provider(Grok));
    let report = d.engine.run(BUILD, &mut d.ui).await;
    assert!(report.status == TurnStatus::NoRoute && report.message.contains("security"), "{:?} {}", report.provider, report.message);
}

#[tokio::test]
async fn opencode_go_is_told_of_background_work_by_its_cli_and_not_in_the_message() {
    for (provider, told) in [(ProviderId::OpenCodeGo, false), (Codex, true)] {
        let mut d = desk("background-note", provider);
        d.engine.runtime = Runtime::for_tests(vec![availability(provider, State::Ready)]);
        let (prompt, _) = d.say("add a retry", "echo FIN:ok").await;
        assert_eq!(prompt.contains("(kael: "), told, "{prompt}");
    }
}
