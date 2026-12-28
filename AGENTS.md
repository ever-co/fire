# AGENTS.md — rules for anyone (human or AI agent) working in `ever-co/fire`

Ever Fire makes one machine run AI inference the best possible way. Read [README.md](README.md) first.

## Non-negotiables

1. **One job.** Fire sets up, tunes and operates local inference on the machine it runs on. No apps, no plugins,
   no fleet management — those belong to Ever One. Say no to scope creep here.
2. **No hard-coded install logic.** "What to install on which machine, and how to tune it" lives in the knowledge
   base (its own repository) as articles and recipes. Code in this repo knows how to probe a machine, read the
   knowledge base, run a recipe step safely, supervise a process and measure it — nothing engine-specific.
   Supporting a new engine must not need a change here.
3. **Reviewed recipes only.** The setup agent selects and parameterises recipes; it acts through a fixed set of
   typed actions (download + verify, run a recipe step, write config, start/stop a service, benchmark, ask the
   user). There is no free shell, not even as a fallback. On a user's own machine, privileged or irreversible
   steps (drivers, reboot, system packages) need an explicit confirmation; every run writes a plan and a journal
   so it can be audited, resumed and undone.
4. **Local first.** Nothing may require a cloud service or a subscription. The local-brain path must always work.
5. **No database.** State is files on disk: config, journal, benchmark history.
6. **Privacy.** Anonymous hardware + benchmark results may be shared with the knowledge base (on by default,
   shown and switchable in setup). Nothing else leaves the machine unless it is attached to an Ever One.
   Never collect user names, host names, paths, keys or prompts.
7. **Stack.** Rust (workspace under `crates/`), SolidJS for UI, Tauri for the desktop app. No other language for
   product code without a written reason.
8. **Naming.** Engines, runtimes and models that Fire installs are named plainly. Do **not** mention other
   products — not in code, comments, commits, issues, docs or the knowledge base. A source whose work is used under
   its licence is named in [CREDITS.md](CREDITS.md).
9. **Licence.** Apache-2.0. Every dependency must be compatible (permissive); record anything unusual.
10. **Secrets** never enter the repository. API keys live in the operating system's keychain at run time.

## Workflow

- Branches: `develop` → `stage` → `main`. Work on a feature branch, open a pull request into `develop`.
  Promote by merging the whole branch forward; never cherry-pick onto `stage` or `main`.
- Conventional commits. Small commits, pushed often.
- Spec first: behaviour is written in `specs/` before it is built; update the spec when the behaviour changes.
- Every change that a user can see updates the docs in `apps/docs` in the same pull request.
- Tests: unit tests next to the code; recorded machine profiles drive the agent's planning tests, so a plan can be
  checked without the hardware.
- Security problems are reported privately, never in a public issue: see [SECURITY.md](SECURITY.md).
