# The keys Fire trusts for its own releases

Spec F17, D-F17-25. Every `<role>-<name>.pub` file in this folder is compiled into `fire` (`build.rs`); the
file name binds the role:

| Role | Signs | Trusted on |
|---|---|---|
| `dev-<name>.pub` | every `edge` release, on a push to `develop` (`FIRE_RELEASE_KEY_DEV`) | `edge` only |
| `release-<name>.pub` | `beta` and `stable` releases, on pushes to `stage` and `main` (`FIRE_RELEASE_KEY`) | every channel |

A file is an Ed25519 public key in the PEM form `openssl` reads (`-----BEGIN PUBLIC KEY-----`). Make a pair with
`cargo xtask keygen --role dev --name <name> --out crates/fire-update/keys`: it writes the public half here and
prints the 64-hexadecimal-character seed **once**, for the release pipeline's secret store. The seed never enters the
repository.

Rotation: the next release key is committed here, and shipped in a release, before anything is signed with it.

Until a `dev` key is committed, every release is refused as `RELEASE_KEY_UNTRUSTED` by a build's own keys; a
developer exercises the updater with `fire update --from <dir> --update-keys <dir>` and a throw-away key
(D-F17-26).
