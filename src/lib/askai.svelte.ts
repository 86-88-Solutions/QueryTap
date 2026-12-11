import { api } from './api';

// Whether a provider is saved, shared by every Ask AI button.
export const askAi = $state({ configured: false, loaded: false });
// What the user already confirmed this run of the app.
export const confirmation = $state({ done: false });

export async function refreshAskAi() {
  try {
    askAi.configured = (await api.askAiSettings())?.configured ?? false;
  } catch {
    askAi.configured = false;
  }
  askAi.loaded = true;
}
