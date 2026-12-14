import { invoke } from '@tauri-apps/api/core';
import type { Role } from './transport.svelte';

export type ServerAuth = 'token' | 'sso';

export type ServerProfile = {
  id: number;
  name: string;
  url: string;
  auth: ServerAuth;
  /** The pinned server CA, base64 DER, when its certificate isn't publicly trusted. */
  ca: string | null;
  caFingerprint: string | null;
};

export type PresentedCa = { fingerprint: string; der: string };

export type ServerProbe = {
  url: string;
  version: string;
  apiVersion: number;
  /** The sign-in button label, when the server offers single sign-on. */
  sso: string | null;
  ca: PresentedCa | null;
};

export type ConnectedServer = {
  id: number;
  name: string;
  url: string;
  version: string;
  caller: { name: string; role: Role };
};

export type Servers = {
  profiles: ServerProfile[];
  active: number | null;
  connected: ConnectedServer | null;
};

/** Fired when the app connects, disconnects or signs out. */
export const SERVER_EVENT = 'server-changed';

// These always run in the app: they manage the connection itself.
export const serversApi = {
  servers: () => invoke<Servers>('servers'),
  probeServer: (url: string) => invoke<ServerProbe>('probe_server', { url }),
  saveServer: (profile: ServerProfile, token: string | null) =>
    invoke<ServerProfile>('save_server', { profile, token }),
  deleteServer: (id: number) => invoke<void>('delete_server', { id }),
  connectServer: (id: number) => invoke<ConnectedServer>('connect_server', { id }),
  disconnectServer: () => invoke<void>('disconnect_server'),
  signInServer: (id: number) => invoke<ConnectedServer>('sign_in_server', { id }),
  signOutServer: () => invoke<void>('sign_out_server'),
};
