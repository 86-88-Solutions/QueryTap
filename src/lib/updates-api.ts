import { invoke } from '@tauri-apps/api/core';

export type UpdateSettings = { checkOnLaunch: boolean };
export type Available = { version: string; url: string };
export type UpdateCheck = { current: string; available: Available | null };

export const updatesApi = {
  settings: () => invoke<UpdateSettings>('update_settings'),
  setSettings: (settings: UpdateSettings) => invoke<void>('set_update_settings', { settings }),
  /** The launch check passes `manual: false` and returns null when the user turned it off. */
  check: (manual: boolean) => invoke<UpdateCheck | null>('check_for_updates', { manual }),
  open: (url: string) => invoke<void>('open_release', { url }),
};
