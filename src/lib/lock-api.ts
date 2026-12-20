import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

export type LockStatus = {
  locked: boolean;
  enabled: boolean;
  /** How long until the next passphrase try may run. */
  retryInMs: number;
};

export type LockOptions = { idleMinutes: number; lockOnSleep: boolean };

export type LockSettings = LockOptions & { enabled: boolean };

/** The app lock belongs to this computer, so these calls never go to a server. */
export const lockApi = {
  status: () => invoke<LockStatus>('lock_status'),
  onChange: (handler: () => void): Promise<UnlistenFn> => listen('lock-changed', () => handler()),
  unlock: (passphrase: string) => invoke<void>('unlock', { passphrase }),
  /** Wipes all data and restarts. For a forgotten passphrase. */
  wipe: () => invoke<void>('wipe_locked_app'),
  settings: () => invoke<LockSettings>('lock_settings'),
  enable: (passphrase: string, options: LockOptions) =>
    invoke<void>('enable_lock', { passphrase, options }),
  setOptions: (options: LockOptions) => invoke<void>('set_lock_options', { options }),
  changePassphrase: (current: string, passphrase: string) =>
    invoke<void>('change_lock_passphrase', { current, passphrase }),
  disable: (current: string) => invoke<void>('disable_lock', { current }),
  lockNow: () => invoke<void>('lock_now'),
  activity: () => invoke<void>('lock_activity'),
};
