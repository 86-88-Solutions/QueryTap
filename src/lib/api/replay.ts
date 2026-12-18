import { call } from './transport.svelte';

export type ReplayPace = 'original' | 'fast';

/** What to replay and where. */
export type ReplayRequest = {
  listener: number;
  connection?: number;
  sinceMs?: number;
  untilMs?: number;
  text?: string;
  fingerprint?: string;
  tag?: string;
  /** The listener whose upstream gets the statements. Default: `listener`. */
  target?: number;
  user: string;
  database: string;
  pace: ReplayPace;
  disposable: boolean;
};

/** What the query log or another view picked to replay. */
export type ReplayFrom = Partial<
  Pick<ReplayRequest, 'listener' | 'connection' | 'text' | 'fingerprint' | 'tag'>
>;

export type ReplayPreview = {
  statements: number;
  connections: number;
  truncated: boolean;
  masked: number;
  noParameters: number;
  writes: number;
  copy: number;
};

export type SkipReason = 'masked' | 'no_parameters' | 'writes' | 'copy';

export type ReplayShape = {
  fingerprint: string;
  calls: number;
  beforeUs: number;
  afterUs: number;
  errorsBefore: number;
  errorsAfter: number;
  rowDifferences: number;
  firstError?: string;
};

export type ReplayReport = {
  statements: number;
  replayed: number;
  skipped: number;
  cancelled: boolean;
  elapsedMs: number;
  shapes: ReplayShape[];
  skips: { fingerprint: string; reason: SkipReason; count: number }[];
};

export type ReplayStatus = {
  running: boolean;
  done: number;
  total: number;
  truncated: boolean;
  report: ReplayReport | null;
  error: string | null;
  /** Who started the run, on a server. */
  startedBy?: string;
  /** The target listener's name and upstream. */
  target: string;
  startedAtMs: number;
};

export const replayApi = {
  replayPreview: (request: ReplayRequest) => call<ReplayPreview>('replay_preview', { request }),
  /** The password logs in for this run only. */
  replayStart: (request: ReplayRequest, password: string) =>
    call<void>('replay_start', { request, password }),
  replayStatus: () => call<ReplayStatus>('replay_status'),
  replayCancel: () => call<void>('replay_cancel'),
};
