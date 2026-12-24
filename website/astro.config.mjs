// @ts-check
import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';

const repo = 'https://github.com/86-88-Solutions/QueryTap';

export default defineConfig({
  site: 'https://querytap.app',
  integrations: [
    starlight({
      title: 'QueryTap',
      description:
        'Open source desktop proxy for PostgreSQL, MySQL and MariaDB that logs every query and flags slow queries, N+1 patterns and SELECT * without LIMIT.',
      logo: { light: './src/assets/logo-light.svg', dark: './src/assets/logo-dark.svg', alt: 'QueryTap' },
      favicon: '/favicon.svg',
      head: [
        { tag: 'link', attrs: { rel: 'icon', href: '/favicon-32.png', sizes: '32x32', type: 'image/png' } },
        { tag: 'link', attrs: { rel: 'apple-touch-icon', href: '/apple-touch-icon.png' } },
      ],
      social: [{ icon: 'github', label: 'GitHub', href: repo }],
      editLink: { baseUrl: `${repo}/edit/main/website/` },
      customCss: [
        '@fontsource/ibm-plex-sans/400.css',
        '@fontsource/ibm-plex-sans/500.css',
        '@fontsource/ibm-plex-sans/600.css',
        '@fontsource/ibm-plex-sans-condensed/600.css',
        '@fontsource/ibm-plex-sans-condensed/700.css',
        '@fontsource/ibm-plex-mono/400.css',
        '@fontsource/ibm-plex-mono/600.css',
        './src/styles/tokens.css',
        './src/styles/starlight.css',
      ],
      sidebar: [
        {
          label: 'Start here',
          items: [
            { label: 'Introduction', slug: 'docs' },
            { label: 'Getting started', slug: 'docs/getting-started' },
          ],
        },
        {
          label: 'Using QueryTap',
          items: [
            { label: 'Listeners', slug: 'docs/listeners' },
            { label: 'MySQL and MariaDB', slug: 'docs/mysql' },
            { label: 'Upstream TLS', slug: 'docs/upstream-tls' },
            { label: 'Client TLS', slug: 'docs/tls' },
            { label: 'Query log', slug: 'docs/query-log' },
            { label: 'Query groups', slug: 'docs/query-groups' },
            { label: 'Timeline', slug: 'docs/timeline' },
            { label: 'Explain a query', slug: 'docs/explain' },
            { label: 'Indexes', slug: 'docs/indexes' },
            { label: 'Replay', slug: 'docs/replay' },
            { label: 'Ask AI', slug: 'docs/ask-ai' },
            { label: 'Detection rules', slug: 'docs/detection-rules' },
            { label: 'Settings', slug: 'docs/settings' },
            { label: 'CI mode', slug: 'docs/ci-mode' },
          ],
        },
        {
          label: 'Security',
          items: [
            { label: 'Encryption and deletion', slug: 'docs/data-protection' },
            { label: 'App lock', slug: 'docs/app-lock' },
            { label: 'Audit log', slug: 'docs/audit-log' },
          ],
        },
        {
          label: 'Teams',
          items: [
            { label: 'Run a server', slug: 'docs/server' },
            { label: 'Remote mode', slug: 'docs/remote-mode' },
            { label: 'Single sign-on', slug: 'docs/sso' },
            { label: 'MCP server', slug: 'docs/mcp' },
          ],
        },
        {
          label: 'Project',
          items: [
            { label: 'Changelog', slug: 'docs/changelog' },
            { label: 'Contributing', slug: 'docs/contributing' },
          ],
        },
      ],
    }),
  ],
});
