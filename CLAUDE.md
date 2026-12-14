# TickWatch

- Every plan must include a recommended model for executing it.
- After finishing a task, run `/ponytail:ponytail-audit`.

## Git workflow

- Work on a feature branch (e.g. `feature/lists`), never directly on `master`. Commit per phase.
- After the tests pass, merge the feature branch into `homolog`.
- The user merges `homolog` into `master` and creates the release tag. Never commit, tag or push to `master`.
