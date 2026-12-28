---
title: "Open source"
description: "Ever Fire is open source under the Apache License 2.0: where the repository is, the licence and notices, how to report a vulnerability and how to contribute."
sidebar_position: 18
---

Ever Fire™ is open source, licensed under the **Apache License 2.0**.

## The repository

The source of Fire's programs, the desktop app, the page Fire serves, the specifications and these pages is in
one repository: [github.com/ever-co/fire](https://github.com/ever-co/fire).

## The licence and the notices

`LICENSE` at the top of the repository is the Apache License 2.0. `NOTICE` names the product, its licence and the
third-party material in the repository's test data.
`THIRD-PARTY-NOTICES.txt` lists the third-party code compiled into Fire's programs, into the desktop app and into
its pages — every crate and package, its version and licence, and the text of each licence once. It is generated
from the build's lock files (`cargo xtask notices`), and the release checklist fails when it is not current. Every
package of Fire carries all three, and the Linux system packages put them in `/usr/share/doc/ever-fire`.

Every source file begins with the line `SPDX-License-Identifier: Apache-2.0` in its language's comment form
(a test fails on a file without it). Every dependency must have a permissive licence, and the pipeline
checks that on every change.

## No warranty

Fire is provided as is, without warranty of any kind, and you use it at your own risk. What that covers, security
incidents included, is on [Warranty and liability](/warranty).

## Reporting a vulnerability

Please do not open a public issue. Report it privately, through the repository's
[private vulnerability reporting](https://github.com/ever-co/fire/security/advisories/new) (preferred) or by
e-mail to `security@ever.co`. `SECURITY.md` at the top of the repository says what to include and what to expect.
The threats Fire is built against, and what each control does not cover, are on [Security](/security).

## Contributing

Pull requests are welcome. `CONTRIBUTING.md` at the top of the repository says how to build and test, how a change
is made, and the rules every change follows; [Building from source](/building) has the commands.

## The knowledge base

The [knowledge base](/knowledge-base) is a separate repository of Markdown articles and recipes,
`ever-co/fire-kb`. What to install on which machine, and how to tune it, is changed there rather than in Fire's
code.

It uses recipes and measurements that other people published under open licences. Its
[CREDITS.md](https://github.com/ever-co/fire-kb/blob/develop/CREDITS.md) names each of these projects, its licence and
what was taken from it. Each article lists the pages its facts were read on.
