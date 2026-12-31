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
  /** The client certificate shown to the server. Its key stays in the OS keychain. */
  clientCert?: ClientCertInfo | null;
};

export type ClientCertInfo = { name: string; serial: string; expiresAtMs: number };

/** A PKCS#12 (.p12) file from `querytapd cert issue`, with its password. */
export type CertificateFile = { path: string; password: string };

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
  /** The database engines the server accepts. */
  engines: string[];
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
  probeServer: (url: string, certificate: CertificateFile | null = null) =>
    invoke<ServerProbe>('probe_server', { url, certificate }),
  /** Without `profile.clientCert` and `certificate`, the server's certificate is removed. */
  saveServer: (
    profile: ServerProfile,
    token: string | null,
    certificate: CertificateFile | null = null,
  ) => invoke<ServerProfile>('save_server', { profile, token, certificate }),
  deleteServer: (id: number) => invoke<void>('delete_server', { id }),
  connectServer: (id: number) => invoke<ConnectedServer>('connect_server', { id }),
  disconnectServer: () => invoke<void>('disconnect_server'),
  signInServer: (id: number) => invoke<ConnectedServer>('sign_in_server', { id }),
  signOutServer: () => invoke<void>('sign_out_server'),
};
