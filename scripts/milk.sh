#!/bin/sh
# Runs one prompt with the subscription of Codex, Claude Code or OpenCode Go.
set -eu

usage() {
  cat >&2 <<'END'
Usage: milk.sh <codex|claude|opencode> <folder> <prompt|-> [--model NAME] [--minutes N]

  -              Read the prompt from standard input, for example: < task.md
  --model NAME   Use this model. OpenCode needs an opencode-go/ model, and starts
                 with opencode-go/kimi-k3. The others use their own default.
  --minutes N    Stop after this time. The default is 40.

In a Git repository the work happens in a new worktree with the last commit, so
your own files don't change. Any other folder is changed directly.
END
  exit 2
}
fail() { echo "milk.sh: $1" >&2; exit 2; }

[ $# -ge 3 ] || usage
cli=$1 folder=$2 prompt=$3 model='' minutes=40
shift 3
while [ $# -gt 0 ]; do
  [ $# -ge 2 ] || usage
  case $1 in
    --model) model=$2 ;;
    --minutes) minutes=$2 ;;
    *) usage ;;
  esac
  shift 2
done
case $minutes in ''|*[!0-9]*|0*|?????*) fail "--minutes needs a whole number from 1 to 9999." ;; esac
[ "$prompt" != - ] || prompt=$(cat)
[ -n "$prompt" ] || fail "The prompt is empty."
cd -- "$folder" || exit 2

worktree=''
if git rev-parse --verify -q HEAD >/dev/null 2>&1; then
  worktree=--worktree
  before=$(git worktree list --porcelain | grep '^worktree ')
fi

# With one of these, the CLI would use a paid API and not the subscription.
unset OPENAI_API_KEY CODEX_API_KEY ANTHROPIC_API_KEY ANTHROPIC_AUTH_TOKEN \
  CLAUDE_CODE_USE_BEDROCK CLAUDE_CODE_USE_VERTEX CLAUDE_CODE_USE_FOUNDRY

case $cli in
  codex)
    set -- codex exec --sandbox workspace-write ${worktree:---skip-git-repo-check} ${model:+--model "$model"} - ;;
  claude)
    set -- claude --print --permission-mode auto $worktree ${model:+--model "$model"} ;;
  opencode)
    model=${model:-opencode-go/kimi-k3}
    case $model in opencode-go/?*) ;; *) fail "OpenCode needs an opencode-go/ model. See: opencode models" ;; esac
    # Without --standalone the work would go on in the background after a stop.
    set -- opencode run --standalone --auto $worktree --model "$model" ;;
  *) usage ;;
esac
command -v "$1" >/dev/null || fail "$1 is not installed."

# macOS has no `timeout`. The group also holds what the CLI started.
code=0
printf '%s\n' "$prompt" | perl -e '
  my $minutes = shift;
  defined(my $pid = fork) or die "fork: $!\n";
  if (!$pid) { setpgrp; exec { $ARGV[0] } @ARGV; die "$ARGV[0]: $!\n" }
  setpgrp $pid, $pid;
  my $stop = sub { kill TERM => -$pid; sleep 3; kill KILL => -$pid; exit shift };
  $SIG{ALRM} = sub { print STDERR "milk.sh: Stopped at the time limit ($minutes min).\n"; $stop->(124) };
  $SIG{$_} = sub { $stop->(130) } for qw(INT TERM HUP);
  alarm $minutes * 60;
  waitpid $pid, 0;
  exit($? & 127 ? 128 + ($? & 127) : $? >> 8);
' "$minutes" "$@" || code=$?
if [ -n "$worktree" ]; then
  # More than one if something else made a worktree at the same time.
  if new=$(git worktree list --porcelain | grep '^worktree ' | grep -vxF -- "$before"); then
    printf '%s\n' "$new" | sed 's/^worktree /milk.sh: New worktree: /' >&2
  else
    echo "milk.sh: No new worktree is left." >&2
  fi
fi
exit "$code"
