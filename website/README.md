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
| `src/styles/tokens.css` | Brand colours and fonts, light and dark |
| `src/styles/starlight.css` | Maps the brand tokens onto Starlight |
| `public/_headers` | Response headers |
| `wrangler.jsonc` | Cloudflare deploy config |

## Logo and look

The site uses the "Scope" look: a warm instrument-panel grey with black ink in light mode, and the green scope screen in dark mode. Square corners, ruled boxes, no shadows or gradients. Fonts are IBM Plex Sans, IBM Plex Sans Condensed and IBM Plex Mono, self-hosted through Fontsource.

| File | What it holds |
| --- | --- |
| `src/styles/tokens.css` | All brand colours and fonts, light and dark |
| `src/styles/starlight.css` | Maps the tokens onto Starlight and styles the docs |
| `src/components/Logo.astro` | The Pulse mark as inline SVG, coloured by tokens |
| `src/assets/logo-light.svg`, `logo-dark.svg` | Docs header logo |
| `public/favicon.svg`, `favicon-32.png`, `apple-touch-icon.png`, `icon-512.png` | Browser and share icons |

The source artwork for every icon is in [`assets/brand`](../assets/brand) at the repo root.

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
