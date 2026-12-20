# Kael orchestration demo: a planner splits one request across parallel workers.
# Needs vhs and ttyd, plus real provider CLIs signed in (it spends real quota).
# Run from the repo root:  vhs scripts/demo/orchestration/orchestration.tape
# Kael's state goes to a temporary folder, so nothing here reaches your real session.

Output docs/images/kael-orchestration.gif
Set Shell bash
Set FontSize 15
Set Width 1400
Set Height 860
Set Theme "Catppuccin Mocha"
Set TypingSpeed 25ms
Set PlaybackSpeed 5

Hide
Type "export XDG_STATE_HOME=$(mktemp -d) CODE_ALLOWED_TOOLS='Bash(python3:*) Bash(python:*) Bash(pytest:*) Bash(uvx:*)' && cd $(mktemp -d) && bash $OLDPWD/scripts/demo/orchestration/seed.sh && clear"
Enter
Sleep 2s
Type "kael"
Enter
Sleep 6s
Type "/providers deepseek off"
Enter
Sleep 2s
Type "/providers oathbreaker off"
Enter
Sleep 2s
Type "/providers grok off"
Enter
Sleep 2s
Type "/providers antigravity off"
Enter
Sleep 2s
Type "/mode auto"
Enter
Sleep 2s
Type "/orchestrate on"
Enter
Sleep 2s
Type "/clear"
Enter
Sleep 3s
Show

Type "Build an export feature across four independent areas in parallel: 1) stats.py: add median, mode, variance and stdev with strict input validation; 2) cli.py: argparse with --json and --csv output; 3) security: sanitize CSV output against formula injection and reject paths outside the project; 4) tests and docs: pytest tests for every function plus a README usage section"
Sleep 1s
Enter
Wait+Screen@25m /Worked for/
Sleep 4s
