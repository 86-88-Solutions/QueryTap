# QueryTap website and docs

The site at [querytap.app](https://querytap.app): a landing page plus the docs, built with [Astro](https://astro.build) and [Starlight](https://starlight.astro.build) and served by Cloudflare Workers static assets.

## Develop

Needs Node.js 26 (see `.nvmrc`) and npm.

```sh
npm install
npm run dev       # local dev server at http://localhost:4321
npm run build     # static build into dist/
npm run preview   # serve the build
```

## Layout

| Path | What it holds |
| --- | --- |
| `src/pages/index.astro` | Landing page |
| `src/content/docs/docs/` | Docs pages (Markdown), served under `/docs/` |
| `src/content/docs/404.md` | Not found page |
| `astro.config.mjs` | Site config and docs sidebar |
| `src/styles/tokens.css` | Brand colours and fonts, dark and light |
| `src/styles/starlight.css` | Maps the brand tokens onto Starlight |
| `public/_headers` | Response headers |
| `wrangler.jsonc` | Cloudflare deploy config |

## Swapping in the logo

The logo is a neutral placeholder. When the final mark is ready, replace these three:

1. `src/components/Logo.astro`: inline SVG on the landing page. Keep `stroke` or `fill` as `currentColor`.
2. `src/assets/logo.svg`: docs header logo.
3. `public/favicon.svg`: favicon. It switches colour with `prefers-color-scheme`.

## Deploy

Cloudflare builds from the `website` folder on each push to `main`:

| Setting | Value |
| --- | --- |
| Root path | `website` |
| Build command | `npm run build` |
| Deploy command | `npx wrangler deploy` |
| `NODE_VERSION` | `26` |
| Build watch paths | `website/*`, `CHANGELOG.md` |

The changelog page at `/docs/changelog/` is generated from the repo's `CHANGELOG.md` by `scripts/sync-changelog.mjs`, which runs before `dev` and `build`. Edit `CHANGELOG.md`, not the generated page. Include `CHANGELOG.md` in the build watch paths so a changelog edit redeploys the site.

`wrangler.jsonc` serves `dist/` and returns `dist/404.html` with a 404 status for unknown paths.
