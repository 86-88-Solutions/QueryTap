import { invoke } from '@tauri-apps/api/core';

/** Local MCP: this computer's captures, served to AI assistants. Never sent to a server. */
export type McpStatus = {
  enabled: boolean;
  port: number;
  hasToken: boolean;
  running: boolean;
  url: string;
  error: string | null;
};

export const mcpApi = {
  status: () => invoke<McpStatus>('mcp_settings'),
  save: (enabled: boolean, port: number) =>
    invoke<McpStatus>('set_mcp_settings', { enabled, port }),
  /** A new token, shown once. The old one stops working. */
  newToken: () => invoke<string>('new_mcp_token'),
};
