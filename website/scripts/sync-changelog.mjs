// Copies the repository's CHANGELOG.md into the docs as /docs/changelog/.
// Runs before `npm run dev` and `npm run build`, so the page always matches the file.
// The generated page is gitignored. Edit CHANGELOG.md at the repo root instead.
import { readFile, writeFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';

const source = fileURLToPath(new URL('../../CHANGELOG.md', import.meta.url));
const target = fileURLToPath(new URL('../src/content/docs/docs/changelog.md', import.meta.url));

const changelog = await readFile(source, 'utf8');

const body = changelog
  // Starlight renders the title from frontmatter, so drop the file's own H1.
  .replace(/^# .*\n+/, '')
  // Drop the "how to add an entry" note for contributors.
  .replace(/<!--[\s\S]*?-->\n*/g, '')
  .trim();

const page = `---
title: Changelog
description: New features and bug fixes in each QueryTap release.
editUrl: https://github.com/86-88-Solutions/QueryTap/edit/main/CHANGELOG.md
---

<!-- Generated from CHANGELOG.md by scripts/sync-changelog.mjs. Do not edit. -->

${body}
`;

await writeFile(target, page);
console.log('Synced CHANGELOG.md to src/content/docs/docs/changelog.md');
