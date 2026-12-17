# Refreshing the Thistle Toolkit snapshot

Cargo uses the local `crates/thistle-tk` path, so firmware and simulator builds
use the vendored toolkit offline. The standalone CI check fetches the commit
recorded in `crates/thistle-tk.rev` from `wan0net/thistle-tk`.

Use a clean OS worktree without local build output in the vendor directory and
a separate clean upstream checkout at the verified commit to vendor. From the
OS repository root, set the upstream path and run the following commands. The
fetch reads from the local checkout, so the refresh can run offline.

```sh
(
    set -eu
    upstream=/absolute/path/to/thistle-tk
    test -z "$(git status --porcelain)"
    test -z "$(git -C "$upstream" status --porcelain)"
    sha=$(git -C "$upstream" rev-parse --verify HEAD)
    git fetch --no-tags --update-shallow "$upstream" "$sha"
    git rm -r -- crates/thistle-tk
    git read-tree --prefix=crates/thistle-tk/ "$sha"
    git rm -r --cached --ignore-unmatch -- crates/thistle-tk/.github
    git restore --worktree -- crates/thistle-tk
    printf '%s\n' "$sha" > crates/thistle-tk.rev
    git add -- crates/thistle-tk.rev
    python3 tools/check_thistle_tk_vendor.py --upstream "$upstream"
)
```

Stage changes to both `crates/thistle-tk.rev` and `crates/thistle-tk/` before
checking locally, and review them together with `git diff --cached`. Both
`--print-pin` and `--upstream` read the pin from the OS Git index. The snapshot
check compares the staged vendor files with the pinned upstream tree by path,
Git mode, and object ID. It excludes upstream's root `.github` and rejects
every extra tracked vendor path.
