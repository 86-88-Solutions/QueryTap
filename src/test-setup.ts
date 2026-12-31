import { clearMocks } from '@tauri-apps/api/mocks';
import { cleanup } from '@testing-library/svelte';
import { afterEach, beforeEach, vi } from 'vitest';
import { session } from './lib/api/transport.svelte';

/** The "remote" test project runs every test as if the app showed a server. */
const REMOTE = process.env.QUERYTAP_TRANSPORT === 'remote';

const connected = {
  profiles: [],
  active: 1,
  connected: {
    id: 1,
    name: 'test server',
    url: 'http://127.0.0.1:7420',
    version: '0.5.0',
    engines: ['postgres', 'mysql', 'sqlserver'],
    caller: { name: 'test', role: 'admin' },
  },
};

// Commands sent to a server reach the tests' mocks the way the server sees them: unwrapped
// from the app's `remote` command, with the same name and arguments.
vi.mock('@tauri-apps/api/mocks', async (importOriginal) => {
  const real = await importOriginal<typeof import('@tauri-apps/api/mocks')>();
  return {
    ...real,
    mockIPC: (
      handler: Parameters<typeof real.mockIPC>[0],
      options?: Parameters<typeof real.mockIPC>[1],
    ) =>
      real.mockIPC((cmd, args) => {
        if (cmd === 'remote') {
          const { command, args: inner } = args as {
            command: string;
            args: Record<string, unknown>;
          };
          return handler(command, inner);
        }
        if (REMOTE && cmd === 'servers') return connected;
        return handler(cmd, args);
      }, options),
  };
});

beforeEach(() => {
  session.remote = REMOTE;
  session.role = 'admin';
  session.server = REMOTE ? 'test server' : '';
});

afterEach(() => {
  cleanup();
  clearMocks();
});

globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
};
