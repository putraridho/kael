use super::*;
use crate::{Capabilities, Capability, Evidence, Support, Backend};

fn snapshot(acp: &Acp) -> Capabilities {
    let mut capabilities = Capabilities { extra_dirs: Capability::from_legacy(true),
        mcp: Capability::from_legacy(true), ..Default::default() };
    acp.refine_capabilities(&mut capabilities);
    capabilities
}

#[test]
fn negotiation_refines_evidence_without_blocking_a_provider_before_handshake() {
    let mut acp = Acp::default();
    acp.start(&request(Mode::Ask, None));
    let before = snapshot(&acp);
    assert!(before.extra_dirs.is_supported());
    assert!(before.effort.is_supported());
    assert!(before.streaming.is_supported());
    assert!(before.session_create.is_supported());
    assert!(before.session_resume.is_supported());
    assert!(before.models.is_supported());
    assert!(before.usage.is_supported());
    assert_eq!(before.images.support, Support::Unknown);
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1,"agentCapabilities":{
        "loadSession":true,"promptCapabilities":{"image":true},
        "sessionCapabilities":{"additionalDirectories":{}}
    }}}));
    let initialized = snapshot(&acp);
    assert!(initialized.images.is_supported());
    assert!(initialized.session_resume.is_supported());
    assert_eq!(initialized.extra_dirs.evidence, Some(Evidence::Runtime));
    acp.start(&request(Mode::Ask, None));
    assert_eq!(snapshot(&acp).images.support, Support::Unknown);
    assert_eq!(snapshot(&acp).extra_dirs.evidence, Some(Evidence::Static));
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    let absent = snapshot(&acp);
    assert_eq!(absent.images.support, Support::Unsupported);
    assert!(absent.extra_dirs.is_supported(), "Antigravity passes extra_dirs via --add-dir");
    assert_eq!(absent.session_resume.support, Support::Unsupported);

    let mut grok = Acp::for_agent(Agent::Grok);
    grok.start(&request(Mode::Ask, None));
    grok.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    assert_eq!(snapshot(&grok).extra_dirs.support, Support::Unsupported);
}

#[test]
fn deepseek_resume_uses_the_advertised_resume_method_and_mcp_refusal_is_runtime() {
    let mut acp = Acp::for_agent(Agent::DeepSeek);
    acp.start(&request(Mode::Ask, None));
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1,"agentCapabilities":{
        "sessionCapabilities":{"resume":{}}, "loadSession":false
    }}}));
    assert!(snapshot(&acp).session_resume.is_supported());
    acp.mcp_refused = Some("Agent refused the attached server".into());
    let refused = snapshot(&acp);
    assert_eq!(refused.mcp.support, Support::Unsupported);
    assert_eq!(refused.mcp.evidence, Some(Evidence::Runtime));
    acp.start(&request(Mode::Ask, None));
    assert!(snapshot(&acp).mcp.is_supported());
}

#[test]
fn configured_questions_and_persistent_reasoning_do_not_invent_process_reuse() {
    use crate::infrastructure::claude::claude_cli::ClaudeBackend;
    use crate::infrastructure::codex::codex_cli::CodexBackend;
    assert!(!ClaudeBackend::claude().capabilities().questions.is_supported());
    let claude = ClaudeBackend::claude().in_session().asking_questions();
    assert!(claude.capabilities().questions.is_supported());
    assert!(claude.capabilities().multiselect.is_supported());
    let codex = CodexBackend::new("codex", "workspace-write").with_persistent(true);
    assert!(codex.persistent());
    assert!(codex.capabilities().questions.is_supported());
    assert_eq!(codex.capabilities().persistent_execution.support, Support::Unsupported);
}
