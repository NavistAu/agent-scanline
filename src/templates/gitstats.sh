if ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  echo "worktree="
  exit 0
fi
gd=$(git rev-parse --git-dir 2>/dev/null)
wt=""
case "$gd" in
  */worktrees/*) wt=${gd##*/worktrees/}; wt=${wt%%/*} ;;
esac
echo "worktree=$wt"
