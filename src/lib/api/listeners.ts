import { call } from './transport.svelte';

export type CaptureLevel = 'statements' | 'parameters' | 'responses';

/** `mysql` covers MySQL and MariaDB. */
export type Engine = 'postgres' | 'mysql' | 'sqlserver';

export type ListenerDef = {
  id: number;
  name: string;
  engine: Engine;
  bindHost: string;
  bindPort: number;
  upstreamHost: string;
  upstreamPort: number;
  autoStart: boolean;
  capture: CaptureLevel;
  tlsMode: 'off' | 'no-verify' | 'verify';
  tlsCaFile: string;
  tlsClientCert: string;
  tlsClientKey: string;
  clientTls: 'off' | 'allow' | 'require';
  /** `local`: QueryTap's CA. `ca`: your CA files sign it. `certificate`: used as is. Paths to PEM files. */
  clientTlsSource: 'local' | 'ca' | 'certificate';
  clientTlsCert: string;
  clientTlsKey: string;
};

export type ListenerState = 'running' | 'stopped' | 'error';

export type ListenerStatus = ListenerDef & {
  state: ListenerState;
  error: string | null;
  connections: number;
};

export const listenersApi = {
  listeners: () => call<ListenerStatus[]>('listeners'),
  saveListener: (def: ListenerDef) => call<ListenerStatus>('save_listener', { def }),
  deleteListener: (id: number) => call<void>('delete_listener', { id }),
  startListener: (id: number) => call<void>('start_listener', { id }),
  stopListener: (id: number) => call<void>('stop_listener', { id }),
  startAll: () => call<void>('start_all'),
  stopAll: () => call<void>('stop_all'),
};
