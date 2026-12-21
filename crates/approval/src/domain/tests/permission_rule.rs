use super::*;

#[test]
fn command_line_rules_split_outside_parentheses_only() {
    assert_eq!(super::split_rules("Bash(cargo test) Edit,Bash(git status:*)"), ["Bash(cargo test)", "Edit", "Bash(git status:*)"]);
    assert!(super::split_rules("  ").is_empty());
}

#[test]
fn command_line_rules_allow_what_they_name_and_nothing_more() {
    use super::{allowed_by, split_rules};
    fn bash(command: &str) -> Option<&str> { Some(command) }
    let rules = split_rules("Bash(python3 *) Bash(git status:*) Bash(cargo test) Edit");
    assert!(allowed_by(&rules, "Bash", bash("python3 -c 'import m; print(m.add(2,3))'")));
    assert!(allowed_by(&rules, "Bash", bash("git status --short")));
    assert!(allowed_by(&rules, "Bash", bash("cargo test")));
    assert!(allowed_by(&rules, "Bash", bash("cargo test && git status")));
    assert!(allowed_by(&rules, "Edit", None));
    assert!(!allowed_by(&rules, "Bash", bash("cargo test --release")));
    assert!(!allowed_by(&rules, "Bash", bash("git statusx")));
    assert!(!allowed_by(&rules, "Bash", bash("python3 x.py && rm -rf build")));
    assert!(!allowed_by(&rules, "Bash", bash("python3 $(cat cmd)")));
    assert!(!allowed_by(&rules, "Bash", bash("python3 x.py > out.txt")));
    assert!(!allowed_by(&rules, "Write", None));
    assert!(!allowed_by(&rules, "Bash", None));
    assert!(!allowed_by(&[], "Bash", bash("ls")));
    assert!(allowed_by(&split_rules("Bash"), "Bash", None));
    assert!(allowed_by(&split_rules("Bash"), "Bash", bash("anything at all")));
}

#[test]
fn rule_syntax_is_checked_before_it_is_saved() {
    for ok in ["Bash(cargo test:*)", "Read(//tmp/**)", "WebSearch", "mcp__kael__delegate", "  Write(//a b)  "] {
        assert_eq!(validate_rule(ok).unwrap(), ok.trim());
    }
    for bad in ["", "   ", "Bash(", "Bash()", "Bash( )", "(x)", "9Bash", "Bash(a\nb)", "Ba sh(x)", "Bash(x) y"] {
        assert!(validate_rule(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_rule_has_to_be_one_claude_code_will_read() {
    for bad in ["all", "All", "any", "*", "everything", "bash", "bash(ls:*)", "read(//tmp/**)"] {
        assert!(validate_rule(bad).is_err(), "{bad:?}");
    }
    assert!(validate_rule("all").unwrap_err().contains("/mode auto"));
    assert_eq!(validate_rule("mcp__kael__delegate").unwrap(), "mcp__kael__delegate");
}

/// The allocating matcher `allowed_by` replaced, kept as the reference it must agree with.
fn allowed_by_reference(rules: &[String], tool: &str, command: Option<&str>) -> bool {
    fn spec_matches(spec: &str, words: &[&str]) -> bool {
        if let Some(prefix) = spec.strip_suffix(":*") {
            let want: Vec<&str> = prefix.split_whitespace().collect();
            return !want.is_empty() && words.len() >= want.len() && words[..want.len()] == want[..];
        }
        if spec.contains('*') {
            let (pattern, text) = (spec, words.join(" "));
            let parts: Vec<&str> = pattern.split('*').collect();
            let (first, last) = (parts[0], parts[parts.len() - 1]);
            if !text.starts_with(first) || text.len() < first.len() + last.len() || !text[first.len()..].ends_with(last) {
                return false;
            }
            let mut rest = &text[first.len()..text.len() - last.len()];
            for part in &parts[1..parts.len() - 1] {
                match rest.find(part) {
                    Some(at) => rest = &rest[at + part.len()..],
                    None => return false,
                }
            }
            return true;
        }
        spec.split_whitespace().eq(words.iter().copied())
    }
    if rules.iter().any(|r| r == tool) {
        return true;
    }
    if tool != "Bash" {
        return false;
    }
    let specs: Vec<&str> = rules.iter().filter_map(|r| r.strip_prefix("Bash(")?.strip_suffix(')')).collect();
    let Some(command) = command else { return false };
    let Ok(segments) = split_chain(command) else { return false };
    !specs.is_empty()
        && segments.iter().all(|segment| {
            let words: Vec<&str> = segment.iter().map(|w| w.text.as_str()).collect();
            specs.iter().any(|spec| spec_matches(spec, &words))
        })
}

#[test]
fn matching_agrees_with_the_reference_matcher_on_varied_rules_and_commands() {
    let rule_sets = [
        "Bash(python3 *) Bash(git status:*) Bash(cargo test) Edit",
        "Bash(*) Bash(**) Bash(a*b*c) Bash(*x) Bash(x*) Bash(*a*) Bash(:*) Bash( :*)",
        "Bash(git:*) Bash(git  log  :*) Bash(echo '' *) Bash(cargo  test) Bash(ls)",
        "Bash(npm run *:*) Bash(node *.js) Bash(bash scripts/*.sh) Bash(é*ü) Read",
        "Bash Write",
        "",
    ];
    let commands = [
        "", " ", "ls", "ls -la", "git", "git status", "git status --short", "git log -1", "git  log  -1",
        "cargo test", "cargo  test", "cargo test --release", "python3", "python3 x.py", "python3 -c 'a b'",
        "a b c", "abc", "a c", "xa", "ax", "x", "node app.js", "node app.ts", "bash scripts/run.sh",
        "bash scripts/a/b.sh", "echo ''", "echo '' hi", "''", "'' ''", "é ü", "éü", "npm run build:*",
        "ls && git status", "ls; cargo test", "ls | wc -l", "ls || true", "ls 2>&1", "ls >/dev/null",
        "ls > out", "echo $HOME", "ls &&", "&& ls", "ls\ngit log", "git status && rm -rf /",
    ];
    for set in rule_sets {
        let rules = split_rules(set);
        for command in commands {
            for tool in ["Bash", "Edit", "Read", "Write"] {
                for command in [Some(command), None] {
                    assert_eq!(allowed_by(&rules, tool, command), allowed_by_reference(&rules, tool, command), "{set:?} {tool} {command:?}");
                }
            }
        }
    }
}
