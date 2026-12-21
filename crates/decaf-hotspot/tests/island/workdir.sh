# Sourced by run.sh, ref.sh and controls.sh: a work directory holds game code (the inner jar, the
# stored island's woven classes), so it may not lie where a commit or an upload of the tree would
# take it. Every git worktree is such a place, whatever it ignores.
outside_git() { # work dir
  local d
  d=$(realpath -m "$1")
  while [ "$d" != / ]; do
    if [ -e "$d/.git" ]; then
      echo "work dir $1 is inside the git worktree $d: it would hold game code; use one outside" >&2
      return 1
    fi
    d=$(dirname "$d")
  done
}
