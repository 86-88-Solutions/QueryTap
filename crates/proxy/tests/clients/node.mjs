import pg from 'pg';

const client = new pg.Client({ connectionString: process.env.QT_URL });
await client.connect();
const { rows } = await client.query('select $1::int + 1 as answer', [41]);
if (rows[0].answer !== 42) throw new Error(`unexpected ${rows[0].answer}`);
await client.end();
