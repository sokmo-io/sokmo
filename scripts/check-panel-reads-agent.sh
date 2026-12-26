#!/usr/bin/env bash
# Whether an older panel reads the answers of a newer agent:
#   scripts/check-panel-reads-agent.sh v0.2.0 crates/sokmo-engine/tests/agent-answers/0.18.0
# The code of that panel release stays in target/panels, and only its engine is built.
set -euo pipefail

[ $# -eq 2 ] || { echo "Usage: $0 <panel tag> <folder of answers>" >&2; exit 2; }
root=$(cd "$(dirname "$0")/.." && pwd)
panel=$root/target/panels/$1
answers=$(cd "$2" && pwd)

if [ ! -d "$panel" ]; then
    mkdir -p "$panel.new"
    git -C "$root" archive "$1" | tar -x -C "$panel.new"
    mv "$panel.new" "$panel"
fi
grep -q AGENT_ANSWERS "$panel/crates/sokmo-engine/tests/agent_answers.rs" 2>/dev/null || {
    echo "$1 cannot check answers. The first panel release with this test can." >&2
    exit 2
}
cd "$panel"
AGENT_ANSWERS=$answers cargo test --locked -p sokmo-engine --test agent_answers -- \
    --exact the_answers_of_a_newer_agent_can_be_read --nocapture
