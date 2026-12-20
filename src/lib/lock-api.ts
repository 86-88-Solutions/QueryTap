import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

export type LockStatus = {
  locked: boolean;
  enabled: boolean;
  /** "Touch ID" or "Windows Hello" when the lock screen can offer it. */
  osAuth: string | null;
  /** How long until the next passphrase try may run. */
  retryInMs: number;
  /** Set when a forgotten passphrase can be reset with the computer's own sign-in. */
  resetWith: string | null;
};

export type LockOptions = { osAuth: boolean; idleMinutes: number; lockOnSleep: boolean };

export type LockSettings = LockOptions & {
  enabled: boolean;
  /** Touch ID or Windows Hello when this computer has it set up. */
  osAuthName: string | null;
};

/** The app lock belongs to this computer, so these calls never go to a server. */
export const lockApi = {
  status: () => invoke<LockStatus>('lock_status'),
  onChange: (handler: () => void): Promise<UnlistenFn> => listen('lock-changed', () => handler()),
  unlock: (passphrase: string) => invoke<void>('unlock', { passphrase }),
  unlockWithOs: () => invoke<void>('unlock_with_os'),
  resetWithOs: () => invoke<void>('reset_lock_with_os'),
  /** Wipes all data and restarts. For a forgotten passphrase with no OS sign-in. */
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
