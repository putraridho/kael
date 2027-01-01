use crate::domain::worker_command::worker_may_run;

#[test]
fn a_worker_runs_read_only_and_project_commands_inside_its_folder() {
    for command in [
        "ls -la src",
        "cat Cargo.toml",
        "grep -rn TODO src",
        "kael-grep -g '*.rs' TODO src",
        "git status",
        "git diff",
        "git log --oneline -5",
        "git show HEAD",
        "cargo test --quiet",
        "cargo check",
        "npm test",
        "sed -n 10,40p src/main.rs",
        "git diff | head -50",
        "wc -l src/lib.rs",
        "git log --oneline HEAD~3",
        "git diff origin/main..HEAD",
        "rg -n \"strip_ansi|CLAUDE_BIN\" src/",
        "rg -n \"mcp_tool_called|mcp_session\" .",
        "rg --files -g '*Preview*' docs/",
        "rg -n \"^## \" docs/a.md && rg -n x src | head -20",
        "find dashboard -maxdepth 4 -not -path '*/node_modules/*'",
        "find dashboard -maxdepth 4 | head -50",
        "fd -e rs src",
        "git status && find . -name '*.rs'",
        "node --version",
        "cargo --version",
        "RUSTFLAGS=\"-D warnings\" cargo test -p kael-turn infrastructure::audit_export::stream",
        "RUSTFLAGS=\"-D warnings\" cargo test -p kael-turn domain::audit_export::schema && RUSTFLAGS=\"-D warnings\" cargo test -p kael-turn infrastructure::audit_export::encode",
        "rg -n \"/audit|audit\\.jsonl|kael \" docs/guide.md | head -n 40",
    ] {
        assert!(worker_may_run(command), "{command}");
    }
}

#[test]
fn a_worker_never_commits_uses_the_network_or_runs_what_a_person_must_allow() {
    for command in [
        "git add .",
        "git commit -m x",
        "git push",
        "npm view react",
        "docker ps",
        "kubectl get pods",
        "brew search x",
        "curl https://example.com",
        "rm -rf target",
        "python3 x.py",
        "sh -c ls",
        "find . -delete",
        "echo $HOME",
        "cat a > b",
        "find . -name x -exec rm {} ;",
        "find . -execdir sh -c x {} +",
        "find . -fprint out",
        "rg --pre ./x foo",
        "rg --pre=./x foo",
        "rg --hostname-bin ./x foo",
        "fd -x rm",
        "fd -HX rm",
        "fd --exec rm",
        "./build --version",
        "node x.js",
        "node --version x",
        "git status && git commit -m x",
        "rg foo && git add .",
        "LD_PRELOAD=./x.so cargo test",
        "PATH=/tmp cargo test",
        "rg -e foo /etc",
        "rg --files /etc",
    ] {
        assert!(!worker_may_run(command), "{command}");
    }
}

#[test]
fn a_worker_stays_inside_its_worktree() {
    for command in [
        "cat /etc/passwd",
        "cat ~/.ssh/id_rsa",
        "ls ~",
        "cat ../secret",
        "cat src/../../x",
        "ls /",
        "grep -r key /home",
        "kael-grep key /home",
        "kael-grep /etc/passwd -e key",
        "git diff --no-index /etc/hosts a",
        "grep --file=/etc/x y",
        "git -C/tmp status",
        "head -n5 x/../../y",
        "cat ~root/x",
        "ls ..",
        "rg key /etc",
        "find / -name id_rsa",
        "find ~ -name x",
        "fd x ..",
    ] {
        assert!(!worker_may_run(command), "{command}");
    }
}

#[test]
fn a_worker_filters_a_pipe_and_enters_a_subfolder() {
    for command in [
        "find dashboard/crates xtask/src -maxdepth 3 -type f | sort",
        "find turnout/crates -type f -name '*.rs' | sort",
        "git ls-files | sort | uniq",
        "git ls-files | sort -u",
        "rg -n foo src | sort -t: -k2 -n | head -20",
        "ls | sort -r | uniq -c",
        "cd turnout && cargo test -p turnout-kit",
        "cd turnout && cargo test -p turnout-sessions",
        "cd dashboard/native && cargo test",
        "cd turnout && find crates -name '*.rs' | sort",
        "cd turnout && cd crates && ls",
    ] {
        assert!(worker_may_run(command), "{command}");
    }
}

#[test]
fn a_worker_negates_and_groups_find_tests() {
    for command in [
        "find packages/editor/src/shell -type f ! -name '*.test.*' | sort",
        "find node_modules packages -maxdepth 5 -name \"*.d.ts\" \\( -path \"*cursor*\" -o -path \"*codex*\" \\)",
        "find . \\( -name '*.rs' -o -name '*.toml' \\) ! -path './target/*'",
        "rg -n foo my\\ dir",
        "rg -n \"2026-01-30|persistence_name|localStorage\\+cookie|\\$stored_person_properties\" apps/web/node_modules/posthog-js 2>/dev/null || find . -path '*posthog-js*' -maxdepth 4",
        "rg -n \"say \\\"hi\\\" or \\`x\\` or a\\\\b\" src",
    ] {
        assert!(worker_may_run(command), "{command}");
    }
    for command in [
        "! rm -rf src",
        "ls && ! rm x",
        "find . !-name x",
        "echo !x",
        "find . ! -name x -exec rm {} \\;",
        "find . \\( -delete \\)",
        "\\rm -rf src",
        "find \\/etc -name x",
        "find \\~ -name x",
        "find .\\./x",
        "ls \\\nrm x",
        "ls \\",
        "rg \"\\\\$HOME\" src",
        "rg \"\\\\`id`\" src",
        "rg \"x\\",
        "find . ! -name x | sh",
    ] {
        assert!(!worker_may_run(command), "{command}");
    }
}

#[test]
fn a_filter_that_writes_a_file_and_a_cd_that_leaves_the_worktree_stay_refused() {
    for command in [
        "ls | sort -o out",
        "ls | sort -o=out",
        "ls | sort -uo out",
        "ls | sort --output=out",
        "ls | sort --out out",
        "ls | sort --compress-program=sh",
        "ls | sort -T x",
        "ls | uniq in out",
        "uniq in out",
        "cd /etc && ls",
        "cd ~ && ls",
        "cd .. && ls",
        "cd turnout/../.. && ls",
        "cd && ls",
        "cd -P turnout && ls",
        "cd 'turnout x' && ls",
        "cd turnout",
        "cd turnout && rm -rf target",
        "cd turnout && git commit -m x",
        "cd turnout && python3 x.py",
        "cd turnout && cargo test | sort -o out",
        "cd turnout && curl https://example.com",
        "cd turnout; git add .",
    ] {
        assert!(!worker_may_run(command), "{command}");
    }
}

#[test]
fn a_worker_runs_the_projects_python_tests_but_not_arbitrary_python() {
    for command in [
        "python3 -m pytest",
        "python3 -m pytest -q",
        "python3 -m pytest -q tests/test_money.py",
        "python3 -m pytest -q 2>&1 | tail -15",
        "python -m pytest -x",
        "python3.12 -m pytest",
        "pytest -q",
        "pytest tests/test_report.py -k total",
        "python3 -m unittest discover",
        "cd backend && python3 -m pytest -q",
    ] {
        assert!(worker_may_run(command), "{command}");
    }
    for command in [
        "python3 -c 'import os; os.system(\"id\")'",
        "python3 -m http.server",
        "python3 -m pip install x",
        "python3 -m pytest -p evil_plugin",
        "pytest -pevil",
        "python3 -m pytest /etc",
        "python3 /tmp/x.py",
        "python3 tests/run.py",
        "python3 ../x.py",
        "python3 script",
        "python3 -S x.py",
        "python3",
    ] {
        assert!(!worker_may_run(command), "{command}");
    }
}

#[test]
fn a_worker_runs_the_projects_js_tests_and_checks_but_not_arbitrary_npx_or_scripts() {
    for command in [
        "npx vitest run src/domain/docs/hooks/__tests__/use-export-pdf.test.ts",
        "npx --no-install vitest run src/a.test.ts",
        "npx tsc --noEmit",
        "npx eslint src/a.ts",
        "npx prettier --check src/a.ts",
        "npx jest src/a.test.ts",
        "npx biome check src/",
        "npx oxlint src/",
        "pnpm exec vitest run src/a.test.ts",
        "yarn vitest run src/a.test.ts",
        "./node_modules/.bin/vitest run src/a.test.ts",
        "vitest run src/a.test.ts",
        "npm run ts-check",
        "npm run lint",
        "npm run test:unit",
        "npm run format:check",
        "pnpm run typecheck",
        "pnpm lint src/a.tsx",
        "pnpm format:check src/a.tsx",
        "pnpm test --run && pnpm lint && pnpm ts-check",
        "yarn lint",
        "yarn run build",
        "bun typecheck",
        "npx vitest run src/a.test.ts && npm run ts-check && npx eslint src/a.ts",
        "cd web && npx vitest run src/a.test.ts",
    ] {
        assert!(worker_may_run(command), "{command}");
    }
    for command in [
        "npx -y vitest",
        "npx --yes vitest",
        "npx -p evil vitest",
        "npx --package=evil vitest",
        "npx -c 'rm -rf .'",
        "npx some-random-pkg",
        "npx vitest run /etc/passwd",
        "npx vitest run ../secret.test.ts",
        "npm run deploy",
        "npm run start",
        "npm run db:migrate",
        "npm lint",
        "npm --prefix /tmp run test",
        "pnpm deploy",
        "pnpm start",
        "pnpm --dir /tmp lint",
        "yarn add vitest",
        "pnpm exec sh -c ls",
        "node -e 'console.log(1)'",
    ] {
        assert!(!worker_may_run(command), "{command}");
    }
}
