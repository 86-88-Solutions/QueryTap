---
title: Contributing
description: How to help build QueryTap, and how to work on this website.
---

QueryTap is open source under MIT or Apache-2.0, at your choice. Contributions of code, docs, bug reports and ideas are welcome.

## Before you start

- Read the [contributing guide](https://github.com/86-88-Solutions/QueryTap/blob/main/CONTRIBUTING.md) and the [code of conduct](https://github.com/86-88-Solutions/QueryTap/blob/main/CODE_OF_CONDUCT.md).
- Check [open issues](https://github.com/86-88-Solutions/QueryTap/issues), or open one to discuss a larger change first.
- Keep each pull request to one feature or one fix.

## Working on the website and docs

The site lives in the `website` folder and uses [Astro](https://astro.build) with [Starlight](https://starlight.astro.build). You need Node.js 26 (see `website/.nvmrc`).

```sh
cd website
npm install
npm run dev
```

Docs pages are Markdown files in `website/src/content/docs/docs/`. Add a new page there, then add it to the sidebar in `website/astro.config.mjs`.

## Contact

- General questions: [hello@querytap.app](mailto:hello@querytap.app)
- Security reports: [security@querytap.app](mailto:security@querytap.app). Please do not open public issues for vulnerabilities.
- Code of conduct reports: [conduct@querytap.app](mailto:conduct@querytap.app)
