import type { Engine } from './api';

type EngineInfo = {
  name: string;
  /** The name of the server in the listener form. */
  server: string;
  /** Default ports: where the listener binds, and where the database listens. */
  bind: number;
  upstream: number;
};

export const engines: Record<Engine, EngineInfo> = {
  postgres: { name: 'PostgreSQL', server: 'PostgreSQL server', bind: 6543, upstream: 5432 },
  mysql: { name: 'MySQL', server: 'MySQL or MariaDB server', bind: 3307, upstream: 3306 },
  sqlserver: { name: 'SQL Server', server: 'SQL Server', bind: 14330, upstream: 1433 },
};

/** The first local port at or after the engine's default that no listener uses. */
export function freePort(engine: Engine, taken: number[]): number {
  let port = engines[engine].bind;
  while (taken.includes(port)) port += 1;
  return port;
}

/** What to put in an app's settings to reach a listener, with the client it is for. */
export function connectionStrings(
  engine: Engine,
  bindHost: string,
  port: number,
): { client: string; text: string }[] {
  const host = bindHost === '0.0.0.0' ? '127.0.0.1' : bindHost;
  if (engine === 'sqlserver') {
    return [
      {
        client: '.NET',
        text: `Server=${host},${port};Database=DATABASE;User Id=USER;Password=PASSWORD`,
      },
      {
        client: 'JDBC',
        text: `jdbc:sqlserver://;serverName=${host};port=${port};databaseName=DATABASE;user=USER;password=PASSWORD`,
      },
    ];
  }
  const address = host.includes(':') ? `[${host}]` : host;
  return [{ client: '', text: `${engine}://USER:PASSWORD@${address}:${port}/DATABASE` }];
}
