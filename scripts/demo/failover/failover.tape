# Kael failover demo. Needs vhs (https://github.com/charmbracelet/vhs), plus the real `claude`
# and `codex` signed in. Run from the repo root:  vhs scripts/demo/failover/failover.tape
# The stand-in `claude` in bin/ makes every Claude turn hit its usage limit, so Kael moves
# the turn to another provider; nothing else is faked. Kael's state goes to a temporary
# folder, so the demo's cooldowns never reach your real session.

Output docs/images/kael-failover.gif
Set Shell bash
Set FontSize 16
Set Width 1200
Set Height 640
Set Theme "Catppuccin Mocha"
Set TypingSpeed 40ms

Hide
Type "export PATH=$PWD/scripts/demo/failover/bin:$PATH XDG_STATE_HOME=$(mktemp -d) && cd $(mktemp -d) && git init -q && clear"
Enter
Type "kael"
Enter
Sleep 3s
Type "/providers antigravity off"
Enter
Sleep 1s
Type "/providers grok off"
Enter
Sleep 1s
Type "/providers deepseek off"
Enter
Sleep 1s
Type "/providers oathbreaker off"
Enter
Sleep 1s
Type "/mode auto"
Enter
Sleep 1s
Type "/clear"
Enter
Sleep 2s
Show

Type "why does def total(xs): return sum(xs[1:]) skip the first item?"
Enter
Sleep 30s
Ctrl+D
