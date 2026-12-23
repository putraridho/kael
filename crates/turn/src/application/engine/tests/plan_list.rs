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
/// hands a plan over (`HAND:text`, `|` for a new line) and reports its own list (`TODO:text`).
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
        c.arg("-c").arg(self.script).current_dir(&req.dir);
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
            Some(("HAND", t)) => {
                let input = kael_approval::infrastructure::tool_input_wire::tool_input_from_json(&json!({ "plan": t.replace('|', "\n") }));
                vec![Event::PermissionRequest(PermissionRequest { id: "q".into(), tool: "ExitPlanMode".into(), summary: "plan".into(), input, blocked_path: None })]
            }
            Some(("TODO", t)) => vec![Event::Todos(vec![backend::Todo { text: t.into(), state: backend::TodoState::Doing }])],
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
    let repo = Repo::new(&format!("plan-{name}"), true);
    let state = std::env::temp_dir().join(format!("jev-plan-state-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&state);
    let (script, prompts): (Arc<Mutex<&'static str>>, Arc<Mutex<Vec<String>>>) = (Arc::new(Mutex::new("echo FIN:ok")), Arc::default());
    let (s, p, plans) = (script.clone(), prompts.clone(), DbPlans::new(state.clone()));
    let config = state.join("mcp-plan.json");
    let tool = PlanTool {
        store: Arc::new(plans.clone()),
        server: Arc::new(move |conversation| McpAttachment { name: "kaelplan".into(), command: "kael".into(), args: vec![conversation.into()], config_path: config.clone(), quiet: true }),
    };
    let engine = rig_in(repo.0.clone(), &states_for(&[provider]), OK)
        .engine
        .with_track_changes(true)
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
