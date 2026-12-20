import { invoke } from '@tauri-apps/api/core';

/**
 * Where the app's data comes from. Local mode calls the app's own commands. Remote mode sends
 * the same commands, with the same arguments, to the connected QueryTap server.
 */
export type Role = 'viewer' | 'operator' | 'admin';

export const session = $state<{ remote: boolean; role: Role; server: string }>({
  remote: false,
  role: 'admin',
  server: '',
});

/** Commands a server runs. Everything else (Ask AI, OS trust store, updates) stays local. */
const SERVER_COMMANDS = new Set([
  'listeners',
  'queries',
  'query_stats',
  'timeline',
  'index_suggestions',
  'query_trends',
  'compare_stats',
  'tag_keys',
  'tag_stats',
  'rules',
  'issue_groups',
  'tuning',
  'masking',
  'storage',
  'plan_history',
  'history_plan',
  'query_plan',
  'auto_explain',
  'explain_login',
  'explain_writes',
  'ca_status',
  'inline_params',
  // Operator and up
  'explain_query',
  'mute_query',
  'unmute_query',
  'set_tuning',
  'set_rules',
  'recheck',
  'start_listener',
  'stop_listener',
  'start_all',
  'stop_all',
  'replay_preview',
  'replay_status',
  'replay_start',
  'replay_cancel',
  // Admin
  'tokens',
  'create_token',
  'rotate_token',
  'revoke_token',
  'save_listener',
  'delete_listener',
  'set_masking',
  'test_masking',
  'apply_masking',
  'set_retention',
  'prune_captures',
  'clear_captures',
  'count_deletable',
  'delete_captures',
  'compact_store',
  'set_auto_explain',
  'regenerate_ca',
  'audit_log',
  'audit_actions',
  'verify_audit',
]);

export function runsOnServer(command: string): boolean {
  return SERVER_COMMANDS.has(command);
}

/** Calls a command here or on the connected server. */
export function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (session.remote && runsOnServer(command)) {
    return invoke<T>('remote', { command, args: args ?? {} });
  }
  return invoke<T>(command, args);
}

const rank: Record<Role, number> = { viewer: 0, operator: 1, admin: 2 };

/** Whether the caller may do what needs `role`. Local mode can do everything. */
export function can(role: Role): boolean {
  return !session.remote || rank[session.role] >= rank[role];
}
