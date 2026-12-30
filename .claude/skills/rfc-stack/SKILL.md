---
name: rfc-stack
description: Implement an accepted homie RFC as a gh stack, from a working branch to merged layers on main. Use when asked to implement RFC NNNN, or to split finished RFC work into stacked PRs.
---

# Implement an accepted RFC as a stack

Follow `CLAUDE.md` (product rules, config drift, UI rules) and load the
`gh-stack` skill. The RFC must be `accepted`. If it is `draft`, stop and
ask.

## 1. Build it whole on a working branch

1. `git switch main && git pull --ff-only && git switch -c rfcNNNN/wip`.
2. Implement everything: tests from the RFC's "Test cases" table first,
   then code, `CONFIG.md` and an example in `examples/` for every new or
   changed config key, `web/` and `web/src/api.ts` when the JSON shape
   changes, `CLAUDE.md` layout rows, and an "Implementation notes"
   section in the RFC for every deviation.
3. Verify before splitting (skip the build steps where `CLAUDE.local.md`
   forbids local builds: CI verifies them):
   - `cargo fmt --all --check`
   - `cargo clippy --all-targets --all-features -- -D warnings`
   - `cargo test --all-features` (includes `config_md_has_no_drift` and
     `examples_load`)
   - `cd web && bun install && bun run lint && bun run build` when the UI
     changed
   - `cargo deny check` when a dependency was added
4. `git commit -m "wip: rfc NNNN"`. Never push this branch.

## 2. Split into layers

Plan the layers before touching branches. The usual order:

1. `rfcNNNN/tests`: `test(<scope>): rfc NNNN <topic> cases, ignored`
2. one layer per domain, inner first: shared modules (`src/config.rs`,
   `secret.rs`, `http.rs`, `cache.rs`), then `src/integrations/<domain>`,
   then `src/auth` or `src/server`: `feat(<scope>): ...`
3. `rfcNNNN/web`: the UI in `web/` and `web/src/api.ts`, when the RFC has
   a UI part
4. `rfcNNNN/config`: the config section and wiring, `CONFIG.md`,
   `examples/`, `deploy/` and `charts/` when they change

Rules for the split:

- A layer compiles, lints and passes tests alone. Code a layer needs moves
  down to the first layer that uses it (record that in the PR body).
- A new required CI job goes in the bottom layer with a skip guard, or
  `gh stack merge` fails on lower layers that never report it.
- `Cargo.toml` and `Cargo.lock` go in the tests layer when new crates
  appear there.
- A config key and its `CONFIG.md` row land in the same layer, or
  `config_md_has_no_drift` fails on that layer.

### The tests layer

```bash
git switch main && gh stack init rfcNNNN/tests
git checkout rfcNNNN/wip -- <changed tests> <Cargo files>
python3 .claude/skills/rfc-stack/stub.py NNNN <src file>          # stub bodies, ignore tests
python3 .claude/skills/rfc-stack/stub.py NNNN <test file> --tests-only
```

Then by hand:

- In existing test files, ignore only the new tests (`#[ignore = "rfc NNNN"]`).
  Restore the file from `main` plus the new tests if `--tests-only` caught
  old ones.
- `const fn` stubs use `panic!("rfc NNNN")`, not `todo!`.
- Private helpers returning `impl Trait` cannot be stubbed: delete them.
- Unused parameters and fields: `let _ = (a, b);` before the `todo!`.
- New fields on existing structs (and their `None` at every call site) go
  in this layer, so later layers only change logic.

Lint and test, then commit. Every stubbed test must show as ignored, and
no old test may be ignored.

### Each next layer

```bash
gh stack add rfcNNNN/<layer>
git checkout rfcNNNN/wip -- <paths of this layer>
# lint, test, commit
```

The top layer takes the rest: `git checkout rfcNNNN/wip -- .`, then
`git diff rfcNNNN/wip --stat` must be empty and no test may be ignored.

## 3. Submit, check, merge

1. `gh stack submit --auto`, then per PR `gh pr edit <n> --title "<commit
   subject>" --body-file <file>`: what the layer adds, which RFC cases it
   covers. No session links in bodies.
2. `gh pr ready <n>` for each.
3. Wait for checks in the background. On a CI-only failure, read the log
   (`gh run view <id> --log-failed`), fix in the owning layer,
   `gh stack rebase --upstack`, `gh stack push`, batching fixes into one
   push.
4. All green: `gh stack merge <top PR> --squash --yes`, unless the agent
   factory runs the stack (then n8n and the maintainer merge).
5. `git switch main && git pull --ff-only`, delete the local
   `rfcNNNN/*` branches including `wip`.

The RFC stays `accepted` until its release. The release PR sets
`implemented` and the version in `ROADMAP.md`.
