import { defineConfig } from 'vitest/config';
import { svelte } from '@sveltejs/vite-plugin-svelte';

const host = process.env.TAURI_DEV_HOST;

export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: 'ws', host, port: 1421 } : undefined,
    watch: { ignored: ['**/src-tauri/**', '**/crates/**', '**/website/**'] },
  },
  build: {
    target: 'es2022',
  },
  test: {
    environment: 'jsdom',
    include: ['src/**/*.test.ts'],
    setupFiles: ['src/test-setup.ts'],
    // Every frontend test runs twice: against the app's own commands, and through a server.
    projects: [
      { extends: true, test: { name: 'local' } },
      { extends: true, test: { name: 'remote', env: { QUERYTAP_TRANSPORT: 'remote' } } },
    ],
  },
  resolve: process.env.VITEST ? { conditions: ['browser'] } : undefined,
});
