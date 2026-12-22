// Resolve an existing database in the selected Cloudflare account. Neither
// creation nor migration is part of configuration discovery.
import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('.', import.meta.url));
const config = readFileSync(new URL('wrangler.toml', import.meta.url), 'utf8');
const localName = config.match(/^database_name = "([^"]+)"/m)?.[1];
const name = 'colophon-connect-alpha';
if (localName !== 'colophon-connect') throw new Error('Unexpected database name');
let id = process.env.COLOPHON_D1_ID;
if (!id) {
  const output = execFileSync(process.execPath, [
    'node_modules/wrangler/bin/wrangler.js', 'd1', 'list', '--json'
  ], { cwd: root, encoding: 'utf8' });
  const matches = JSON.parse(output).filter(entry => entry.name === name);
  if (matches.length !== 1) throw new Error('Expected exactly one colophon-connect-alpha database');
  id = matches[0].uuid;
}
if (!/^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/i.test(id) || /^0[-0]+$/.test(id)) {
  throw new Error('Expected a real D1 UUID');
}
if (!/^database_id = "[^"]+"$/m.test(config)) throw new Error('Missing D1 binding');
const bound = config.replace(`database_name = "${localName}"`, `database_name = "${name}"`).replace(/^database_id = "[^"]+"$/m, `database_id = "${id}"`);
writeFileSync(new URL('wrangler.remote.toml', import.meta.url),
  bound.trimEnd() + '\n\n[vars]\nCOLOPHON_REGISTRATION = "closed"\n');
console.log('Prepared wrangler.remote.toml for colophon-connect-alpha. No remote changes.');
