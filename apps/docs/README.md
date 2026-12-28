# Ever Fire™ documentation site

The [Docusaurus 3](https://docusaurus.io/) site served at **https://fire-docs.ever.co** (`fire.ever.co` is the product's website) — the docs for
**Ever Fire™**, which makes one machine run AI inference the best possible way (Apache-2.0).
It is the workspace package `ever-fire-docs` in the `ever-co/fire` repo, and it is built the same way
as the Ever One™ docs at one-docs.ever.co and the Ever Zero™ docs at zero-docs.ever.co.

## Layout

- **App (this folder)** — `apps/docs/`
    - `docusaurus.config.ts` — site config (local search, optional Algolia/Sentry, Mermaid)
    - `sidebars.ts` — sidebar configuration (pages are listed explicitly)
    - `src/` — theme overrides (navbar: the Ever wordmark links to https://ever.co, the `/ fire`
      crumb to this site's root; footer, search) and CSS
    - `static/` — logo SVGs, favicon
- **Docs content** — the repo-root `docs/` folder. Docusaurus reads it through `docs.path: '../../docs/'`.

## Local development

From the repo root:

```bash
pnpm install
pnpm dev:docs        # dev server on http://localhost:3000
pnpm build:docs      # production build into apps/docs/build
pnpm --filter ever-fire-docs serve
```

The build fails on a broken internal link (`onBrokenLinks: 'throw'`).

## Deployment

`.github/workflows/k8s-build-docs.yml` builds `.deploy/docker/docs/Dockerfile` and pushes
`ghcr.io/ever-co/ever-fire-docs:{dev,stage,prod}` + `:sha-<sha>` (`develop` → `dev`, `stage` → `stage`,
`main` → `prod`). The image is nginx serving the static build; it needs no build secret and no
private package.

A merge to `main` builds the image. Putting it live is a separate, reviewed step.
