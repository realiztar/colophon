// Interactive deployment of the prebuilt Colophon Connect ALPHA package.
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, statSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline/promises';
import { setTimeout as wait } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

process.chdir(fileURLToPath(new URL('.', import.meta.url)));
process.env.WRANGLER_SEND_METRICS = 'false';
process.env.WRANGLER_HIDE_BANNER = 'true';
const name = 'colophon-connect';
const databaseName = 'colophon-connect-alpha';
const cli = 'node_modules/wrangler/bin/wrangler.js';
const config = ['--config', 'wrangler.remote.toml'];
function run(args, capture = false, allowFailure = false) {
  const result = spawnSync(process.execPath, args, {
    encoding: 'utf8', stdio: capture ? ['ignore', 'pipe', 'inherit'] : 'inherit'
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    if (allowFailure) return;
    throw new Error('Command failed ' + args.slice(0, 3).join(' '));
  }
  return capture ? JSON.parse(result.stdout) : undefined;
}
async function ask(prompt) {
  const input = createInterface({ input: process.stdin, output: process.stdout });
  try { return (await input.question(prompt)).trim(); }
  finally { input.close(); }
}

async function publish() {
  if (!existsSync(cli)) throw new Error('Run npm ci --include=dev first.');
  if (!existsSync('build/index.js') || /^\[build\]/m.test(readFileSync('wrangler.toml','utf8'))) {
    throw new Error('Run this script from the extracted deployment package.');
  }
  run([cli, 'deploy', '--dry-run']);
  if (process.argv.includes('--local-only')) return;
  let user = run([cli, 'whoami', '--json'], true, true);
  if (!user?.loggedIn) {
    run([cli, 'login', '--scopes', 'account:read', 'user:read', 'workers_scripts:write', 'd1:write']);
    user = run([cli, 'whoami', '--json'], true);
  }
  const accounts = user.accounts;
  if (!accounts?.length) throw new Error('No Cloudflare accounts are available.');
  accounts.forEach((a, i) => console.log(i + 1, a.name, a.id));
  const index = accounts.length === 1 ? 0 : Number(await ask('Cloudflare account number → ')) - 1;
  const account = accounts[index];
  if (!account) throw new Error('Invalid account.');
  process.env.CLOUDFLARE_ACCOUNT_ID = account.id;
  const list = () => run([cli, 'd1', 'list', '--json'], true).filter(db => db.name === databaseName);
  let databases = list();
  if (databases.length > 1) throw new Error('Several databases have the same name.');
  console.log('Selected account', account.name, account.id);
  console.log(databases.length ? 'This will back up and update D1 database ' + databases[0].uuid : 'This will create the colophon-connect-alpha D1 database.');
  console.log('This will deploy the public colophon-connect ALPHA Worker and replace any existing code for that Worker.');
  console.log('Confirm only if the account, Worker, and database belong to Colophon.');
  if (await ask('Type PUBLISH to continue → ') !== 'PUBLISH') {
    console.log('Canceled before making changes.');
    return;
  }
  const dir = mkdtempSync(join(homedir(), 'colophon-connect-'));
  console.log('Private deployment directory', dir);
  const existing = databases.length === 1;
  if (!existing) {
    run([cli, 'd1', 'create', databaseName, '--no-update-config']);
    databases = list();
  }
  if (databases.length !== 1 || !databases[0].uuid) throw new Error('Could not verify the D1 database.');
  process.env.COLOPHON_D1_ID = databases[0].uuid;
  run(['prepare-config.mjs']);
  if (existing) {
    const backup = join(dir, 'backup.sql');
    run([cli, 'd1', 'export', databaseName, '--remote', '--output', backup, ...config]);
    if (!statSync(backup).size) throw new Error('The backup is empty. Migrations were skipped.');
    console.log('Keep this backup private', backup);
  }
  run([cli, 'd1', 'migrations', 'apply', databaseName, '--remote', ...config]);
  const output = join(dir, 'deploy.jsonl');
  process.env.WRANGLER_OUTPUT_FILE_PATH = output;
  run([cli, 'deploy', '--keep-vars', ...config]);
  const records = readFileSync(output, 'utf8').trim().split('\n').map(line => JSON.parse(line));
  const deploy = records.findLast(entry => entry.type === 'deploy' && entry.worker_name === name);
  const base = deploy?.targets?.find(url => /^https:\/\/colophon-connect\.[a-z0-9-]+\.workers\.dev$/i.test(url));
  if (!base) throw new Error('Check the workers.dev address in Cloudflare. The service could not be verified.');
  console.log('Checking', base + '/v1/health');
  for (let i = 0; i < 6; i++) {
    if (i) await wait(5000);
    try {
      const res = await fetch(base + '/v1/health', { redirect: 'error', signal: AbortSignal.timeout(8000) });
      if (res.status === 200 && await res.json() === 'ready') {
        console.log('Connect ALPHA is responding and can access D1. Paste this address into Connect server in the app.');
        console.log(base);
        return;
      }
    } catch { /* A newly registered subdomain can take time to resolve. */ }
  }
  throw new Error('Deployment finished, but verification failed. Check /v1/health before using the server.');
}
publish().catch(error => {
  console.error(error.message);
  process.exitCode = 1;
});
