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
        'Open source desktop proxy for Postgres and MySQL that logs every query and flags slow queries, N+1s and risky SQL.',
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
            { label: 'Getting started', slug: 'docs/getting-started', badge: { text: '0.1.0', variant: 'success' } },
          ],
        },
        {
          label: 'Using QueryTap',
          items: [
            { label: 'Listeners', slug: 'docs/listeners', badge: { text: '0.1.0', variant: 'success' } },
            { label: 'Query log', slug: 'docs/query-log', badge: { text: '0.1.0', variant: 'success' } },
            { label: 'TLS and the local CA', slug: 'docs/tls', badge: { text: 'Planned', variant: 'caution' } },
            { label: 'Detection rules', slug: 'docs/detection-rules', badge: { text: '0.1.0', variant: 'success' } },
            { label: 'AI explain', slug: 'docs/ai-explain', badge: { text: 'Planned', variant: 'caution' } },
            { label: 'Settings', slug: 'docs/settings', badge: { text: '0.1.0', variant: 'success' } },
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
