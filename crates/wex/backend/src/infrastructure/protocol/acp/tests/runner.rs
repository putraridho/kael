#[cfg(unix)]
use super::*;
#[cfg(unix)]
use crate::infrastructure::gemini::gemini_cli::{Flavor, GeminiBackend};
#[cfg(unix)]
use crate::{self as backend, Approver, Backend, Decision, PermissionRequest};

#[cfg(unix)]
#[tokio::test]
async fn actual_runner_exchanges_setup_and_tool_approval_over_pipes() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;
    let dir = std::env::temp_dir().join(format!("jev-acp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("fake-agy");
    std::fs::write(&script, r##"#!/usr/bin/python3
import sys,json
assert sys.argv[1:] == ['acp']
def read(): return json.loads(sys.stdin.readline())
def send(obj): print(json.dumps(obj), flush=True)
assert read()['method'] == 'initialize'
send({'id':1,'result':{'protocolVersion':1}})
assert read()['method'] == 'session/new'
send({'id':2,'result':{'sessionId':'s','modes':{'availableModes':[{'id':'accept-edits'},{'id':'default'}]}}})
assert read()['params']['modelId'] == 'gemini-3.8-flash'
send({'id':3,'result':{}})
assert read()['params']['modeId'] == 'default'
send({'id':4,'result':{}})
assert read()['method'] == 'session/prompt'
send({'id':99,'method':'session/request_permission','params':{'sessionId':'s','toolCall':{'toolCallId':'c','kind':'execute','name':'run_command','rawInput':{'command':'git status --short'}},'options':[{'kind':'allow_once','optionId':'ok'},{'kind':'reject_once','optionId':'no'}]}})
decision = read()['result']['outcome']['optionId']
assert decision in ('ok', 'no')
send({'method':'session/update','params':{'sessionId':'s','update':{'sessionUpdate':'agent_message_chunk','content':{'type':'text','text':'Clean.' if decision == 'ok' else 'Command denied.'}}}})
send({'id':5,'result':{'stopReason':'end_turn'}})
assert sys.stdin.read() == ''
"##).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    struct Allow;
    impl Approver for Allow {
        fn decide<'a>(
            &'a self,
            req: &'a PermissionRequest,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Decision> + Send + 'a>> {
            assert_eq!(req.tool, "Bash");
            assert_eq!(req.summary, "git status --short");
            Box::pin(async { Decision::Allow })
        }
    }
    let backend = GeminiBackend::new(Flavor::Antigravity, script.to_string_lossy());
    assert!(backend.interactive());
    let outcome =
        backend::run_turn_with(&backend, &request(Mode::Auto, None), Duration::from_secs(5), &mut |_| {}, &Allow)
            .await;
    let denied = backend::run_turn_with(
        &backend,
        &request(Mode::Ask, None),
        Duration::from_secs(5),
        &mut |_| {},
        &backend::NoApprover,
    )
    .await;
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(denied.unwrap().text, "Command denied.");
    let outcome = outcome.unwrap();
    assert_eq!(outcome.text, "Clean.");
    assert_eq!(outcome.session_id.as_deref(), Some("s"));
}

/// An agent that does as Antigravity does: it names each command's folder, learns nothing from a
/// "rejected" and ends its turn there with no answer. The turn goes on through the real runner.
#[cfg(unix)]
#[tokio::test]
async fn a_run_in_auto_mode_goes_on_after_an_agent_stopped_at_a_skipped_command() {
    use kael_approval::domain::auto_skip::{Refusal, Why};
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("kael-acp-goes-on-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("fake-agy");
    std::fs::write(&script, r##"#!/usr/bin/python3
import sys,json
def send(o): print(json.dumps(o), flush=True)
def upd(u): send({'method':'session/update','params':{'sessionId':'s','update':u}})
n=0
def run(command):
    global n; n+=1; c={'toolCallId':f'c{n}','title':command,'name':'run_command','kind':'execute','status':'pending','rawInput':{'CommandLine':command,'Cwd':'/tmp','WaitMsBeforeAsync':500,'toolSummary':'Run'}}
    upd({'sessionUpdate':'tool_call',**c})
    send({'id':900+n,'method':'session/request_permission','params':{'sessionId':'s','toolCall':c,'options':[{'kind':'allow_once','optionId':'ok'},{'kind':'reject_once','optionId':'no'}]}})
    ok=json.loads(sys.stdin.readline())['result']['outcome']['optionId']=='ok'
    upd({'sessionUpdate':'tool_call_update','toolCallId':c['toolCallId'],'status':'completed' if ok else 'failed'}); return ok
for line in sys.stdin:
    m=json.loads(line); k=m.get('method')
    if k=='session/prompt':
        text=m['params']['prompt'][0]['text']
        commands=['make lint'] if '`npm publish`' in text else ['make docs','npm publish','make lint'] if '`git push --force`' in text else ['make','git push --force','make docs']
        if all(run(c) for c in commands): upd({'sessionUpdate':'agent_message_chunk','content':{'type':'text','text':'Finished.'}})
        send({'id':m['id'],'result':{'stopReason':'end_turn','usage':{'inputTokens':10,'outputTokens':1}}})
    elif k=='initialize': send({'id':m['id'],'result':{'protocolVersion':1}})
    elif k=='session/new': send({'id':m['id'],'result':{'sessionId':'s','modes':{'availableModes':[{'id':'accept-edits'},{'id':'auto'},{'id':'default'}]}}})
    else:
        assert m['params'].get('modeId','default')=='default'
        send({'id':m['id'],'result':{}})
"##).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    #[derive(Default)]
    struct Auto(std::sync::Mutex<Vec<String>>);
    impl Approver for Auto {
        fn decide<'a>(&'a self, req: &'a PermissionRequest) -> std::pin::Pin<Box<dyn std::future::Future<Output = Decision> + Send + 'a>> {
            assert_eq!(req.tool, "Bash");
            let refused = matches!(req.summary.as_str(), "git push --force" | "npm publish");
            if !refused {
                self.0.lock().unwrap().push(req.summary.clone());
            }
            Box::pin(async move { if refused { Decision::Deny { reason: Refusal::new(Why::CannotUndo, "can't be undone").told() } } else { Decision::Allow } })
        }
    }
    let backend = GeminiBackend::new(Flavor::Antigravity, script.to_string_lossy());
    let (auto, mut hints) = (Auto::default(), 0);
    let mut hear = |e: &Event| hints += u32::from(matches!(e, Event::Hint(h) if h.contains("told it to go on")));
    let outcome = backend::run_turn_with(&backend, &request(Mode::Auto, None), std::time::Duration::from_secs(20), &mut hear, &auto).await;
    std::fs::remove_dir_all(dir).unwrap();
    let outcome = outcome.unwrap();
    assert_eq!((outcome.text.as_str(), outcome.usage.input_tokens, hints), ("Finished.", 30, 2));
    assert_eq!(*auto.0.lock().unwrap(), ["make", "make docs", "make lint"]);
}
