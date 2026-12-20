import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

export type StoreStatus =
  | { state: 'opening' }
  | { state: 'encrypting'; percent: number }
  | { state: 'ready' }
  | { state: 'failed'; message: string; canStartFresh: boolean };

/** The local capture store, which always lives on this computer, even in Remote mode. */
export const storeApi = {
  status: () => invoke<StoreStatus>('store_status'),
  onStatus: (handler: (status: StoreStatus) => void): Promise<UnlistenFn> =>
    listen<StoreStatus>('store-status', (e) => handler(e.payload)),
  /** Sets the unreadable store aside and opens a new one. Returns where the old file went. */
  startFresh: () => invoke<string>('start_fresh'),
  changeKey: () => invoke<void>('change_store_key'),
};
