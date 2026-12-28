# Ever Fire Platform

[uri_fire]: https://fire.ever.co
[uri_docs]: https://fire-docs.ever.co
[uri_license]: https://www.apache.org/licenses/LICENSE-2.0
[uri_license_image]: https://img.shields.io/badge/License-Apache%202.0-blue.svg

[![License: Apache 2.0][uri_license_image]][uri_license]
[![Ask DeepWiki](https://deepwiki.com/badge.svg)](https://deepwiki.com/ever-co/fire)

## 🌟 What is it

[Ever® Fire™][uri_fire] - **Local AI, tuned to your machine** - open-source software that sets up, tunes and operates
local AI inference on one machine.

A setup agent inspects the hardware, reads an open Markdown knowledge base, and then installs, benchmarks and tunes
the inference engine and models that fit — for the goal you choose: **Fastest · Faster · Balanced · Smarter ·
Smartest**. Fire runs on your own computer, as a command-line program with a local web page, a dashboard and a desktop
app. No cloud and no subscription are ever required.

How setup works:

1. **Pick the brain that runs setup** — the Ever API, your own key for a cloud provider, or a small local model
   (downloaded only if you choose it).
2. **Fire inspects the machine** — CPU, GPU, memory, disk, drivers, and the engines and models already installed.
3. **You say what you want** — from Fastest to Smartest.
4. **Fire recommends an engine and a model**, with an estimated speed. You can pick any other from the catalog.
5. **It installs, measures and tunes**, showing every step and decision, and asks for your approval first.
6. **A dashboard** then manages local models, services and GPU status. Re-run setup whenever the machine changes.

Ever® Fire™ is a part of [Ever® Platform™](https://ever.co) - The everything platform for businesses™.

## ✨ Features

- **Machine probe** — CPU, GPU, memory, storage, drivers and the engines and model files already on the machine, read
  without changing anything (`fire probe`)
- **Signed knowledge base** — what to install on which machine lives in a separate repository of articles and recipes;
  Fire verifies every release's signature, freshness and file hashes before it uses it (`fire kb sync`)
- **Plans before actions** — `fire plan` prints the engine, the model, the context, the estimated speed with what it
  rests on and every action, and changes nothing
- **Reviewed recipes only** — the setup agent acts through a fixed set of typed actions; every download is checked
  against the signed knowledge base before it is unpacked or run; there is no free shell
- **Install, serve, measure, tune and undo** — every run writes a plan and a journal, can be resumed, and `fire undo`
  takes it back
- **Every platform** — Windows, Linux and macOS on x86-64 and ARM64; the processor alone or NVIDIA, AMD, Intel and
  Apple graphics; steps that need an administrator or a restart run only with your consent, through a separate
  helper that verifies each action
- **Every model type through one endpoint** — text, embeddings, speech-to-text, text-to-speech, images and video on one
  local address, with keys of its own and several engines side by side
- **Setup in the browser and a dashboard** — `fire serve --open` opens Fire's own setup page; the dashboard shows what
  runs, what it uses, the models, the services and their logs, usage, benchmarks and settings
- **Desktop app, installers and updates** — a desktop app (Tauri), an installer and a package for each system, signed
  release documents and updates that are checked, applied and rolled back when they fail
- **Privacy** — anonymous speed results are shared only after you have seen the switch; a hosted brain you
  choose is asked the setup's questions, and nothing else about you or the machine is sent

Engines are kept off the network, the local API listens on the loopback address only, and every write to Fire's state
passes through a redactor. Some paths have run end to end on real hardware only on Windows x86-64 so far;
[Platforms](https://fire-docs.ever.co/platforms) says what has run where.

Read more in the [documentation][uri_docs].

## 🔗 Links

- **<https://fire.ever.co>** — the Ever Fire website.
- **<https://fire-docs.ever.co>** — the Ever Fire documentation.
- **<https://ever.co>** — get more information about our company products.

## 💻 Demo, Testing and Production

Ever® Fire™ runs on your own machine: there is no hosted Fire to sign in to. It is in development: pre-releases
are published for testing and there is no stable release yet. Please build it from source (see [Quick Start](#-quick-start)) and use it cautiously, on a machine you
can afford to experiment on.

### Production

The documentation for the `main` branch is at <https://fire-docs.ever.co>.

### Staging and Development

- Staging (from the `stage` branch): <https://fire-docs-stage.ever.co>.
- Development (from the `develop` branch): <https://fire-docs-dev.ever.co>.

## 🧱 Technology Stack and Requirements

- [Rust](https://www.rust-lang.org) (1.99, pinned in `rust-toolchain.toml`) — the `fire` program, the elevated helper,
  the Windows launcher and the libraries they are made of; a Rust TLS stack with its roots compiled in, so no system
  TLS or crypto library is needed
- [SolidJS](https://www.solidjs.com) / [Vite](https://vite.dev) — the setup view and the dashboard, served from inside
  `fire`
- [Tauri](https://tauri.app) 2 — the desktop app
- [Docusaurus](https://docusaurus.io) — the documentation site
- [TypeScript](https://www.typescriptlang.org), [Node.js](https://nodejs.org) (>= 24) and [pnpm](https://pnpm.io) —
  the web workspace
- No database: state is files on disk, under one state root written through one crate

## 🧰 Apps & Packages

| Path | What |
|---|---|
| `crates/` | the Rust workspace: `fire-cli` (the `fire` binary), `fire-helper` (the elevated helper), `fire-launch` (the Windows launcher), and the libraries — `fire-types`, `fire-state`, `fire-probe`, `fire-kb`, `fire-net`, `fire-recipe`, `fire-store`, `fire-estimate`, `fire-bench`, `fire-brain`, `fire-auth`, `fire-agent`, `fire-engines`, `fire-router`, `fire-server`, `fire-telemetry`, `fire-update` — plus test and release tooling (`fire-eval`, `fire-fuzz`, `fire-standin-engine`, `xtask`) |
| `apps/web` | the setup view and the dashboard (SolidJS), served from inside `fire` |
| `apps/desktop` | the desktop app (Tauri), built as its own workspace |
| `apps/docs` | the documentation site, package `ever-fire-docs` |
| `apps/e2e` | the browser end-to-end suite |
| `docs/` | documentation content (Markdown), read by `apps/docs` |
| `packaging/` | the one-line installers, and the files of the Linux packages |
| `schemas/` | JSON Schema files generated from `fire-types` |
| `scripts/` | the demos and the end-to-end scripts |
| `services/` | two services on Ever's side, never shipped with Fire: the hosted setup-brain gateway and the stats ingest |
| `specs/` | specifications: behaviour is written here before it is built ([`specs/README.md`](specs/README.md)) |
| `tests/` | the fake controller, which manages Fire through its command line and local API alone |
| `.deploy/` | the image of the documentation site |
| `.github/workflows/` | the pipeline: checks, six cross-builds, packages and installers, the nightly suite and the documentation site's image |

## 📄 Documentation

The documentation site is <https://fire-docs.ever.co>, built from [`docs/`](docs/index.md) by [`apps/docs`](apps/docs).
Start with [How setup works](docs/how-setup-works.md), [Principles](docs/principles.md) and the
[`fire` command](docs/cli.md). The specifications are in [`specs/`](specs/README.md), one folder per feature, and the
rules every change follows are in [AGENTS.md](AGENTS.md).

## 🚀 Quick Start

You need the Rust toolchain pinned in `rust-toolchain.toml` (`rustup` picks it by itself).

```sh
cargo run -p fire-cli -- --version
cargo run -p fire-cli -- probe            # what this machine is; changes nothing
```

`scripts/demo-m0.sh` (or `scripts/demo-m0.ps1`) builds `fire` and shows its state root in a throw-away folder,
changing nothing else on the machine. The other commands, from `fire kb sync` and `fire plan` to `fire serve --open`,
are in the [`fire` command](docs/cli.md) reference. The tests run with
`cargo test --workspace`; every crate, the checks a change must pass and the generated files are in
[Building from source](docs/building.md).

The JavaScript side is a pnpm workspace (`apps/web`, `apps/docs`, `apps/e2e` and the desktop app's own pages); it needs
Node 24 or newer:

```sh
pnpm install
pnpm build:docs      # the documentation site, into apps/docs/build
```

See [apps/docs/README.md](apps/docs/README.md) for the documentation site.

## 💌 Contact Us

- [Ever.co Website Contact Us page](https://ever.co/contacts)
- For business inquiries: <mailto:ever@ever.co>
- Please report security vulnerabilities to <mailto:security@ever.co>

## 🔐 Security

Ever® Fire™ follows good security practices, but 100% security cannot be guaranteed in any software!
Ever® Fire™ is provided AS IS without any warranty. Use at your own risk! To the fullest extent the law allows, nobody
who makes it is liable for damage from its use, a security incident or lost data included.
See more details in the [LICENSE](LICENSE) and in [Warranty and liability](https://fire-docs.ever.co/warranty).

Fire installs software and can change system settings when you allow it: review every plan before you approve it, and
keep its local API and model endpoint on the loopback address, where Fire puts them.

If you discover any issue regarding security, please disclose the information responsibly as described in
[SECURITY.md](SECURITY.md), and not by creating a GitHub issue.

## 🛡️ License

We support the open-source community. If you're building awesome non-profit/open-source projects, we're happy to
help — feel free to contact us at <mailto:ever@ever.co> to make a request.

This software is available under the [Apache License, Version 2.0](https://www.apache.org/licenses/LICENSE-2.0)
(Apache-2.0). Every source file carries an `SPDX-License-Identifier: Apache-2.0` header, and a test refuses files
without one. The third-party software the programs contain, each with its licence text, is listed in
[THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt), which `cargo xtask notices` writes.

#### Please see [LICENSE](LICENSE) and [NOTICE](NOTICE) for more information on licenses

## ™️ Trademarks

**Ever**® is a registered trademark of [Ever Co. LTD](https://ever.co).
**Ever® Fire™**, **Ever® One™** and **Ever® Gauzy™** are all trademarks of
[Ever Co. LTD](https://ever.co).

The trademarks may only be used with the written permission of Ever Co. LTD. and may not be used to promote or
otherwise market competitive products or services.

All other brand and product names are trademarks, registered trademarks, or service marks of their respective holders.

## 🍺 Contribute

- Please give us a :star: on Github, it **helps**!
- You are more than welcome to submit feature requests and bug reports in the
  [issues](https://github.com/ever-co/fire/issues).
- Pull requests are always welcome! Please base pull requests against the _develop_ branch and read
  [CONTRIBUTING.md](CONTRIBUTING.md).

## 💪 Thanks to our Contributors

You can view the full list of our [contributors tracked by GitHub](https://github.com/ever-co/fire/graphs/contributors).

<img src="https://contributors-img.web.app/image?repo=ever-co/fire" />

## ⭐ Star History

[![Star History Chart](https://stats-github.ever.co/svg?repos=ever-co/fire&type=Date)](https://stats-github.ever.co/#ever-co/fire&Date)

## ©️ Copyright

#### Copyright © 2026-present, Ever Co. LTD. All rights reserved

## 🔥 P.S

- If you are interested in an Open Business Management Platform (ERP/CRM/HRM), check out our open-source
  [Ever Gauzy](https://github.com/ever-co/gauzy) platform.
- Explore the rest of the [Ever Platform](https://ever.co) family of products.
