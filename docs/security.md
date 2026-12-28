---
title: "Security"
description: "The threats Ever Fire creates for the machine it runs on, the control built against each, what each control does not defend against, and how to report a vulnerability."
sidebar_position: 16
---

Ever Fire installs programs, downloads large files, serves a local API and, when you allow it, makes changes that
need an administrator. Each of those is a way in for someone who means harm. This page lists those threats, the
control Fire has against each today, and what each control does **not** defend against. The last column names
where the control is decided, for readers of the specifications in the repository.

No control makes software completely secure. Fire is provided as is, without warranty, also for damage from a security
incident: see [Warranty and liability](/warranty).

:::note[Status: in development]

This page lists only controls that are built. A threat whose control is not built yet is not on it until it is. Most
controls are proven by Fire's tests on every change; what has run on real machines, and on
which, is said on [Platforms](/platforms).

:::

## Reporting a vulnerability

Please do not open a public issue. Report it privately, through the repository's
[private vulnerability reporting](https://github.com/ever-co/fire/security/advisories/new) (preferred) or by
e-mail to `security@ever.co`. `SECURITY.md` at the top of the repository says what to include and what to expect.

## The threats

| # | The threat | The control | It does not defend against | Where |
|---|---|---|---|---|
| TM-1 | A web page makes your browser call Fire's local API (a cross-site request, or a host name re-pointed at this machine) | the `Host` header must be Fire's own address and port; a request from another origin, or one the browser marks as cross-site, is refused; the control API sends no cross-origin permission; the token is accepted only in a header, which another page cannot set | a browser extension or a program running as you (TM-3) | F12 T5, T6, T19 |
| TM-2 | A program on this machine without the token reads or changes it | every request carries a token — the status and the API's description too; tokens are 256 random bits, compared in constant time; every refusal is one answer, byte for byte. The [model endpoint](/model-endpoint) takes a key of its own on every request, kept only as a hash | a program that can read the token's file (TM-3); programs on this machine once you turn on calls without a key (the endpoint's `keyless_loopback`, off by default) | F12 T2 … T4; F11 |
| TM-3 | A program running as you | **not defended.** It can read the token and the secrets file as it can read any of your files, and Fire cannot tell it from you | — | F12 §3 |
| TM-4 | Another account on this machine | the [state root](/state-on-disk) can be read only by its owner, and on Linux and macOS Fire refuses to read its token when others can; the state root for the whole machine and the helper's ledger only by an administrator | an administrator of the machine | D-F01-21, D-F04-93 |
| TM-5 | Another machine on the network | Fire listens on the loopback address only; no flag, setting or environment value changes that. The one exception is an attached [controller](/managed-mode#an-address-on-the-controllers-network): it may name one more private address, which serves the model endpoint only, over TLS, with a key on every request | a program on this machine that forwards the port (TM-3); Fire adds no firewall rule for the extra address | F12 T1, F19 D-F19-22 |
| TM-6 | A tampered, old or expired knowledge base | every release is signed by keys Fire trusts for its channel, by two signers on `beta` and `stable`; its number only rises; it expires; every file has its SHA-256 in the signed manifest. See [Knowledge base](/knowledge-base) | a signer's key that is stolen: a signature says who signed, not that the content is right — the controls of TM-7 limit what a signed release can do | F03 |
| TM-7 | A harmful recipe that is signed anyway | a closed set of step kinds, typed values, every file pinned by size and hash, the plan shown before anything runs, consent for steps that need an administrator or cannot be undone, and the helper's own check of what it is asked to do. There is no free shell | a step the vocabulary allows and you approve: the review of recipes in the knowledge base, and your own review of the plan, are the defence | F04, F03 |
| TM-8 | A tampered download | size and SHA-256 pinned by the signed release and checked before anything is unpacked or run; only the hosts the release lists; TLS with roots built into Fire; no download goes on without its hash | a file that was already harmful when it was pinned (TM-7) | F05, F03 |
| TM-9 | A harmful model file | Fire reads only a model file's header, with limits, and never opens a format whose reading means running code | a fault in an engine's own reading of a hostile file (TM-10) | F02, F05 |
| TM-10 | An engine that is compromised | engines kept off the network ([Engines kept off the network](/confinement)); a step's writes kept in its own folder | an engine still runs as you and can read what you can. Keeping engines off the network has not yet run on real Linux or macOS machines, nor Windows' firewall rule on a real Windows machine | F10 |
| TM-11 | Instructions hidden in knowledge-base text, in strings read from the machine or in a model's metadata | the [brain](/brains) only chooses among typed actions and the values a recipe allows; its answer is checked and refused when it breaks a rule; text from outside is shown as text, never run as a command or drawn as markup | a brain that picks a worse but allowed option: the plan you review shows it | F07, F09, F13 |
| TM-12 | A program asks the helper for an arbitrary change | the helper carries out one step of a signed recipe with values that recipe allows, behind your system's own prompt, and undoes only what its own ledger holds. See [Administrators and restarts](/approvals-and-restarts) | you approving the prompt for a program that is not Fire: until builds are signed with the project's certificate, Windows names no publisher for any program | F04 D-F04-75 |
| TM-13 | A secret leaks through a log, a journal, an error or an address | secrets are kept in `secrets.json`, which only you can read (the operating system's keychain is planned); every secret is registered with a redactor that removes it from what Fire writes; no token is accepted in an address; error sentences are fixed, never built from what a client sent | TM-3 | F01, F12 T7, T8 |
| TM-14 | Data leaves the machine without you knowing | only scrubbed benchmark rows, and only while sharing is on, with the exact bytes shown first and every exchange kept as a receipt; what a brain off the machine is sent is shown; Fire's own update check carries no identifier. See [Privacy](/privacy) | what you choose to send to a brain off the machine | F18, F07, F17 |
| TM-15 | A tampered or older Fire is installed | the release's two documents are signed, by keys built into Fire per channel; a release older than the newest this computer has seen is refused; every program has its hash; a new release must start and answer before it replaces the old one, and with the service it is put back when it does not | a stolen signing key. The Windows programs of `beta` and `stable` are signed by their publisher, Ever Co. LTD; those of `edge`, and the macOS programs until [Apple's certificate](/releasing#apples-certificate-and-key) is in the pipeline, are not, so for them your system cannot tell you who published them | F17 |
| TM-16 | An attached [controller](/managed-mode) with more reach than was agreed | attaching asks for consent and is shown wherever Fire shows its state; the controller has a token of its own, kept only as a hash; its policy approves only plans made from signed, reviewed recipes, and never a system change nobody has verified; every change of the attachment is recorded with who made it; `fire detach` ends it and its token | what the policy you accepted allows, such as setups and restarts without a click | F19 |
| TM-17 | Fire's own supply chain | the build's tools pinned by SHA-256; every dependency checked for licence, source and known advisories; builds from the lock files only; release keys used only by the build pipeline | a harmful change in a dependency that is not yet known | F17 |
| TM-18 | The local API is flooded | fixed limits on connections, the size of a request's headers and body, event streams, and time; past a limit the answer is immediate | load on the machine that does not come through Fire | F12 T12 … T16 |
| TM-19 | Another account on this machine calls an engine's own port directly, around Fire's keys | **partly open.** Engines listen on loopback ports Fire chooses, which every account of the machine can reach. Where an engine's definition says how it takes a credential (in a variable, in a file or in its settings file), each start gets a secret of its own that only Fire presents; an engine that takes none is open to every program on the machine, and Fire's record of the engine says so (`upstream_auth: none`). What to do for those engines is still to be decided | an engine that takes no credential | F10 D-F10-13, D-F10-142, F11 |
