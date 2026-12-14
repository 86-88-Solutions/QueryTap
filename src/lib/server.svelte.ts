import { listen } from '@tauri-apps/api/event';
import { serversApi, SERVER_EVENT, type ConnectedServer } from './api/servers';
import { session } from './api/transport.svelte';

/** The connected server, for the sidebar and Settings > Server. */
export const remote = $state<{ connected: ConnectedServer | null; error: string }>({
  connected: null,
  error: '',
});

/** Reads the connection from the app and points the transport at it. */
export async function syncSession() {
  const { connected } = await serversApi.servers();
  remote.connected = connected;
  session.remote = connected !== null;
  session.role = connected?.caller.role ?? 'admin';
  session.server = connected?.name ?? '';
}

/** At start: reconnect to the server picked last time. Stays in Local mode if that fails. */
export async function startSession() {
  await listen(SERVER_EVENT, () => syncSession());
  const { active, connected } = await serversApi.servers();
  if (active !== null && !connected) {
    try {
      await serversApi.connectServer(active);
    } catch (e) {
      remote.error = `Could not reconnect to the server: ${e}`;
    }
  }
  await syncSession();
}
