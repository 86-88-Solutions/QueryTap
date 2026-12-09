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
      // Placeholder mark. Swap src/assets/logo.svg and public/favicon.svg when the logo is chosen.
      logo: { src: './src/assets/logo.svg', alt: 'QueryTap' },
      favicon: '/favicon.svg',
      social: [{ icon: 'github', label: 'GitHub', href: repo }],
      editLink: { baseUrl: `${repo}/edit/main/website/` },
      customCss: [
        '@fontsource-variable/inter',
        '@fontsource-variable/jetbrains-mono',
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
            { label: 'TLS and the local CA', slug: 'docs/tls' },
            { label: 'Detection rules', slug: 'docs/detection-rules' },
            { label: 'AI explain', slug: 'docs/ai-explain' },
            { label: 'Settings', slug: 'docs/settings' },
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
