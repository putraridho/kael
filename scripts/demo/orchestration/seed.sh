#!/bin/sh
# A tiny Python project for the orchestration demo, made in the current (empty) folder.
set -e
git init -q
cat > stats.py <<'EOF'
def mean(xs):
    return sum(xs) / len(xs)
EOF
cat > cli.py <<'EOF'
import sys
from stats import mean

def main(argv):
    xs = [float(a) for a in argv[1:]]
    print(f"mean: {mean(xs)}")

if __name__ == "__main__":
    main(sys.argv)
EOF
cat > test_stats.py <<'EOF'
from stats import mean

def test_mean():
    assert mean([1, 2, 3]) == 2
EOF
printf '# stats\n\nSmall statistics helpers.\n' > README.md
git add -A
git -c user.name=demo -c user.email=demo@example.com commit -qm "stats: mean and a cli"
