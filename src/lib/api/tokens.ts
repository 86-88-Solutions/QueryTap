import { call, type Role } from './transport.svelte';

/** An API token on the connected server. The secret is never sent back. */
export type ApiToken = {
  id: number;
  name: string;
  role: Role;
  createdAtMs: number;
  lastUsedAtMs: number | null;
  lastUsedFrom: string | null;
  expiresAtMs: number | null;
  /** Until when the secret from before the last rotation still works. */
  oldSecretUntilMs: number | null;
};

/** A new secret, shown once, with its token. */
export type IssuedToken = { token: string; record: ApiToken };

/** The server's tokens that expire within a week, sent to admins. */
export const TOKENS_EXPIRING_EVENT = 'tokens-expiring';

const DAY_MS = 24 * 60 * 60 * 1000;

/** Whether a token expires within a week and has not expired yet. */
export function expiresSoon(token: ApiToken, now: number): boolean {
  return (
    token.expiresAtMs !== null && token.expiresAtMs > now && token.expiresAtMs - now <= 7 * DAY_MS
  );
}

export const tokensApi = {
  tokens: () => call<ApiToken[]>('tokens'),
  /** `expiresDays` of null takes the server's default; 0 means never. */
  createToken: (name: string, role: Role, expiresDays: number | null) =>
    call<IssuedToken>('create_token', { name, role, expiresDays }),
  rotateToken: (id: number) => call<IssuedToken>('rotate_token', { id }),
  revokeToken: (id: number) => call<void>('revoke_token', { id }),
};
