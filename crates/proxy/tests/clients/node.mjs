import { readFileSync } from 'node:fs';
import pg from 'pg';

const ca = process.env.QT_CA;
const client = new pg.Client({
  connectionString: process.env.QT_URL,
  ssl: ca ? { ca: readFileSync(ca) } : undefined,
});
await client.connect();
const { rows } = await client.query('select $1::int + 1 as answer', [41]);
if (rows[0].answer !== 42) throw new Error(`unexpected ${rows[0].answer}`);
await client.end();
