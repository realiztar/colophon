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
    throw new Error('Falló ' + args.slice(0, 3).join(' '));
  }
  return capture ? JSON.parse(result.stdout) : undefined;
}
async function ask(prompt) {
  const input = createInterface({ input: process.stdin, output: process.stdout });
  try { return (await input.question(prompt)).trim(); }
  finally { input.close(); }
}

async function publish() {
  if (!existsSync(cli)) throw new Error('Primero ejecutá npm ci --include=dev');
  if (!existsSync('build/index.js') || /^\[build\]/m.test(readFileSync('wrangler.toml','utf8'))) {
    throw new Error('Usá la carpeta del paquete precompilado.');
  }
  run([cli, 'deploy', '--dry-run']);
  if (process.argv.includes('--local-only')) return;
  let user = run([cli, 'whoami', '--json'], true, true);
  if (!user?.loggedIn) {
    run([cli, 'login', '--scopes', 'account:read', 'user:read', 'workers_scripts:write', 'd1:write']);
    user = run([cli, 'whoami', '--json'], true);
  }
  const accounts = user.accounts;
  if (!accounts?.length) throw new Error('No hay cuentas disponibles.');
  accounts.forEach((a, i) => console.log(i + 1, a.name, a.id));
  const index = accounts.length === 1 ? 0 : Number(await ask('Número de cuenta de Cloudflare → ')) - 1;
  const account = accounts[index];
  if (!account) throw new Error('Cuenta inválida.');
  process.env.CLOUDFLARE_ACCOUNT_ID = account.id;
  const list = () => run([cli, 'd1', 'list', '--json'], true).filter(db => db.name === databaseName);
  let databases = list();
  if (databases.length > 1) throw new Error('Encontré varias bases con el mismo nombre.');
  console.log('Cuenta seleccionada', account.name, account.id);
  console.log(databases.length ? 'Se respaldará y actualizará D1 ' + databases[0].uuid : 'Se creará la base D1 colophon-connect-alpha.');
  console.log('Se publicará el Worker público colophon-connect (ALPHA). Si ya existe, se reemplazará el código.');
  console.log('Confirmá solo si la cuenta, el Worker y la base corresponden a Colophon.');
  if (await ask('Escribí PUBLICAR para continuar → ') !== 'PUBLICAR') {
    console.log('Cancelado antes de hacer cambios.');
    return;
  }
  const dir = mkdtempSync(join(homedir(), 'colophon-connect-'));
  console.log('Carpeta privada del despliegue', dir);
  const existing = databases.length === 1;
  if (!existing) {
    run([cli, 'd1', 'create', databaseName, '--no-update-config']);
    databases = list();
  }
  if (databases.length !== 1 || !databases[0].uuid) throw new Error('No se pudo verificar D1.');
  process.env.COLOPHON_D1_ID = databases[0].uuid;
  run(['prepare-config.mjs']);
  if (existing) {
    const backup = join(dir, 'backup.sql');
    run([cli, 'd1', 'export', databaseName, '--remote', '--output', backup, ...config]);
    if (!statSync(backup).size) throw new Error('Respaldo vacío. No se aplicaron migraciones.');
    console.log('Guardá esta copia en privado', backup);
  }
  run([cli, 'd1', 'migrations', 'apply', databaseName, '--remote', ...config]);
  const output = join(dir, 'deploy.jsonl');
  process.env.WRANGLER_OUTPUT_FILE_PATH = output;
  run([cli, 'deploy', '--keep-vars', ...config]);
  const records = readFileSync(output, 'utf8').trim().split('\n').map(line => JSON.parse(line));
  const deploy = records.findLast(entry => entry.type === 'deploy' && entry.worker_name === name);
  const base = deploy?.targets?.find(url => /^https:\/\/colophon-connect\.[a-z0-9-]+\.workers\.dev$/i.test(url));
  if (!base) throw new Error('Revisá la dirección de workers.dev en Cloudflare. No se verificó el servicio.');
  console.log('Comprobando', base + '/v1/health');
  for (let i = 0; i < 6; i++) {
    if (i) await wait(5000);
    try {
      const res = await fetch(base + '/v1/health', { redirect: 'error', signal: AbortSignal.timeout(8000) });
      if (res.status === 200 && await res.json() === 'ready') {
        console.log('Connect ALPHA responde y tiene acceso a D1. En Servidor de Connect pegá');
        console.log(base);
        return;
      }
    } catch { /* A newly registered subdomain can take time to resolve. */ }
  }
  throw new Error('La publicación terminó pero la verificación falló. Revisá /v1/health antes de usar el servidor.');
}
publish().catch(error => {
  console.error(error.message);
  process.exitCode = 1;
});
