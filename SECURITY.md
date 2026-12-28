# Security Policy

Thank you for helping keep Ever® Fire™ and its users safe. This page explains how to report a security vulnerability
and what happens after you do.

## Supported versions

Security fixes are made on the `develop` branch and ship with the next release. We support:

| Version                                                | Supported                        |
| ------------------------------------------------------ | -------------------------------- |
| The `develop` branch and the builds made from it       | Yes                              |
| The latest release, once [releases][releases] are cut  | Yes                              |
| Older releases                                         | No: please upgrade to the latest |

This covers everything in this repository: the `fire` program and its local API, the model endpoint and the page it
serves (the setup view and the dashboard), the elevated helper `fire-helper`, the Windows launcher, the desktop app,
the installers and packages, the signed release documents and the update path, and the two services under
`services/` (the hosted setup-brain gateway and the stats ingest).

Problems in an inference engine or a model that Fire installs belong to that engine's or model's own project.
Problems in the knowledge base's articles and recipes belong to the knowledge-base repository (`ever-co/fire-kb`).

## Reporting a vulnerability

**Please do not report security vulnerabilities in public GitHub issues, discussions or pull requests.**

Report them privately, in one of these two ways:

1. **GitHub private vulnerability reporting (preferred):** open
   <https://github.com/ever-co/fire/security/advisories/new>. Only you and the maintainers can see the report, and we
   can discuss it, prepare the fix in a private fork and publish the advisory from the same place.
2. **Email:** <mailto:security@ever.co>.

Anything that could change a machine without the person's consent is treated as critical by default: running a step
that was not in the approved plan, escaping the fixed set of typed actions, a recipe or artifact accepted without a
valid signature or pin, privilege escalation through `fire-helper`, an update that installs unsigned or rolled-back
code, and an undo that removes something Fire did not create. So are reaching the local API or the model endpoint
without the token or key, reaching them from another machine, and anything that leaks a key, a token, a path, a host
name or a prompt.

Please include as much of the following as you can:

- the affected component (command, local API route, model endpoint route, page, `fire-helper`, installer or package,
  desktop app, update path, service) and the version or commit;
- the operating system and architecture, and whether Fire runs for one user or as a system install;
- the type of issue (for example an unapproved action, a signature or pin check bypassed, path traversal while
  unpacking, privilege escalation, authentication bypass, injection, XSS, secret exposure);
- step-by-step instructions to reproduce it, with a proof of concept if you have one;
- the impact: what an attacker can do, and what access they need first (another program on the machine, another
  account, a malicious release or artifact, the network);
- any configuration the issue depends on (flags, settings, environment variables, a development knowledge-base source
  or key).

Please test only on a machine and an installation of your own, preferably a throw-away one: Fire installs software and
can change system settings when you allow it. Do not test against Ever's hosted services (the setup-brain gateway, the
knowledge-base and release downloads, the stats ingest) or other people's machines or data, and do not run
denial-of-service or spam tests against our services.

## What happens next

- We aim to acknowledge your report promptly, and we keep you updated while we investigate and fix it.
- We fix confirmed issues on `develop`, release the fix, and publish a GitHub Security Advisory (with a CVE when one
  applies) once a fixed release is available.
- We credit reporters in the advisory, unless you ask us not to.
- Please keep the details private until the advisory is published.

No reward is offered for reports.

## Security notes for running Fire

- Fire's local API and model endpoint listen on the loopback address only. Do not forward their ports to other
  machines; the model endpoint's calls without a key (`keyless_loopback`) are off by default and are best left off on
  a shared machine.
- The admin token and the endpoint keys live in Fire's state root, readable by the install's owner only. Treat them
  like passwords; a program that can read them can act as you.
- A development knowledge-base source or key (`fire kb sync --kb-source`, `--kb-keys`) is accepted only as development
  trust. Use it only for your own development work, never on a machine you rely on.
- Review the plan before you approve it. Steps that need an administrator or a restart are shown as such and run only
  with your consent, one verified action at a time.
- Install Fire only from the signed release documents of this project or build it yourself from source.

The threats Fire is built against, and what each control does not cover, are described in
[`docs/security.md`](docs/security.md) and in the specifications under [`specs/`](specs/README.md).

[releases]: https://github.com/ever-co/fire/releases
