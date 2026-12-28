# crates/fire-kb/keys

The **public** keys Fire trusts for knowledge-base releases. They are compiled into the binary with `include_str!`
(spec F03, D-F03-3): nothing at run time can add a key — not a file in the state root, not an environment variable,
not a download.

```text
keys/
  <channel>/              edge, beta or stable
    <role>-<name>.pub     a key trusted for this channel, in minisign format
```

`<role>` is `dev`, `maintainer` or `ci`, and **the file name binds the role**. A signature whose trusted comment
claims another role for the same key is refused (`ROLE_MISMATCH`). The policy per channel is in
[the spec](../../../specs/F03-knowledge-base-client/spec.md), D-F03-5: `edge` accepts one `dev` signature or both
`maintainer` and `ci`; `beta` and `stable` require both.

A secret key never lives here, or anywhere in this repository. These files are copies of
`ever-co/fire-kb/keys/<channel>/`, and a copy is made by hand when the knowledge base publishes a key — that is
the point: **rotation is a Fire release**. A verified manifest's `keys.next` is recorded and shown by
`fire kb status`, so an operator can see which key the next release will use, but Fire does not trust it until a
build carries it.

For a bundle a contributor compiled and signed themselves, use `fire kb sync --kb-source <dir> --kb-keys <dir>`
(D-F03-13): it replaces this key set for that one local directory, marks the release `trust: development`, and
cannot raise the anti-rollback floor.
