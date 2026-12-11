import { invoke } from '@tauri-apps/api/core';
import type { Plan } from './explain';

export type AskAiKind = 'anthropic' | 'openai' | 'local';

export type AskAiSettings = {
  kind: AskAiKind | null;
  preset: string;
  baseUrl: string;
  model: string;
};

export type AskAiSettingsView = AskAiSettings & {
  hasKey: boolean;
  /** Set when the OS keychain is not reachable. */
  keychainError: string | null;
  /** A provider is saved and ready. */
  configured: boolean;
};

export type AskAiFinding = { rule: string; detail: string };

/** What to ask about. The backend loads the stored SQL, plan and findings by `queryId`. */
export type AskAiRequest = {
  queryId: number;
  plan?: Plan | null;
  findings?: AskAiFinding[];
};

export type AskAiPrompt = { system: string; user: string };

export const askAiApi = {
  askAiSettings: () => invoke<AskAiSettingsView>('ask_ai_settings'),
  setAskAiSettings: (settings: AskAiSettings, apiKey: string | null) =>
    invoke<AskAiSettingsView>('set_ask_ai_settings', { settings, apiKey }),
  askAiModels: (baseUrl: string, withKey: boolean) =>
    invoke<string[]>('ask_ai_models', { baseUrl, withKey }),
  testAskAi: (settings: AskAiSettings, apiKey: string | null) =>
    invoke<void>('test_ask_ai', { settings, apiKey }),
  askAiPreview: (request: AskAiRequest) => invoke<AskAiPrompt>('ask_ai_preview', { request }),
  askAi: (request: AskAiRequest) => invoke<string>('ask_ai', { request }),
};

export type Preset = { id: string; label: string; kind: AskAiKind; baseUrl: string };

export const presets: Preset[] = [
  {
    id: 'openrouter',
    label: 'OpenRouter',
    kind: 'openai',
    baseUrl: 'https://openrouter.ai/api/v1',
  },
  {
    id: 'huggingface',
    label: 'Hugging Face router',
    kind: 'openai',
    baseUrl: 'https://router.huggingface.co/v1',
  },
  { id: 'eurouter', label: 'EUrouter', kind: 'openai', baseUrl: 'https://api.eurouter.ai/api/v1' },
  { id: 'groq', label: 'Groq', kind: 'openai', baseUrl: 'https://api.groq.com/openai/v1' },
  { id: 'together', label: 'Together', kind: 'openai', baseUrl: 'https://api.together.xyz/v1' },
  { id: 'mistral', label: 'Mistral', kind: 'openai', baseUrl: 'https://api.mistral.ai/v1' },
  { id: 'openai', label: 'OpenAI', kind: 'openai', baseUrl: 'https://api.openai.com/v1' },
  { id: 'custom', label: 'Custom', kind: 'openai', baseUrl: '' },
  { id: 'ollama', label: 'Ollama', kind: 'local', baseUrl: 'http://localhost:11434/v1' },
  { id: 'lmstudio', label: 'LM Studio', kind: 'local', baseUrl: 'http://localhost:1234/v1' },
  { id: 'llamacpp', label: 'llama.cpp server', kind: 'local', baseUrl: 'http://localhost:8080/v1' },
];

export const DEFAULT_ANTHROPIC_MODEL = 'claude-sonnet-5-5';
