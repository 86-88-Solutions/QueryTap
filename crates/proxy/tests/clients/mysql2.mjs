import { readFileSync } from 'node:fs';
import mysql from 'mysql2/promise';

const ca = process.env.QT_CA;
const conn = await mysql.createConnection({
  host: '127.0.0.1',
  port: Number(process.env.QT_PORT),
  user: process.env.QT_USER,
  password: process.env.QT_PASSWORD,
  ssl: ca ? { ca: readFileSync(ca) } : undefined,
});
// execute() prepares the statement on the server and sends 41 as a binary parameter.
const [rows] = await conn.execute('select ? + 1 as answer', [41]);
if (Number(rows[0].answer) !== 42) throw new Error(`unexpected ${rows[0].answer}`);
await conn.end();
