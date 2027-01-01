// The host packages' declarations, as an installed consumer sees them:
// a scratch project with node_modules links to @able.online/aluminium, @able.online/aluminium-node
// and @able.online/aluminium-bun, type-checked strictly under NodeNext (TS7016 here
// meant a package had no declarations). Run by `npm run typecheck`.
import { mkdtempSync, mkdirSync, symlinkSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawnSync } from 'node:child_process';

const packages = fileURLToPath(new URL('../../', import.meta.url));
const tsc = join(packages, 'aluminium-ts', 'node_modules', 'typescript', 'bin', 'tsc');
const dir = mkdtempSync(join(tmpdir(), 'alu-host-types-'));
try {
  mkdirSync(join(dir, 'node_modules', '@able.online'), { recursive: true });
  const link = (target, name) => symlinkSync(join(packages, target), join(dir, 'node_modules', name), 'junction');
  link('aluminium-ts', '@able.online/aluminium');
  link('aluminium-node', '@able.online/aluminium-node');
  link('aluminium-bun', '@able.online/aluminium-bun');
  writeFileSync(join(dir, 'package.json'), JSON.stringify({ type: 'module' }));
  writeFileSync(
    join(dir, 'tsconfig.json'),
    JSON.stringify({
      compilerOptions: { target: 'ES2022', module: 'NodeNext', moduleResolution: 'NodeNext', strict: true, noEmit: true, preserveSymlinks: true, lib: ['ES2022'], types: [] },
      files: ['consumer.ts'],
    }),
  );
  writeFileSync(
    join(dir, 'consumer.ts'),
    `import { run, open, protocolVersion, type Session, type RunOptions } from '@able.online/aluminium-node';
import * as bun from '@able.online/aluminium-bun';
import { devClient, devMode, changeSetFromFiles, DevRefusal, type DevResult } from '@able.online/aluminium-node/dev';
import * as bunDev from '@able.online/aluminium-bun/dev';
import type { MainNative } from '@able.online/aluminium/host/runner.js';

const options: RunOptions = { headless: true };
const code: Promise<number> = run('app.ts', options);
void run('app.ts', { windows: { winui: true } });
void bun.run('app.ts', { windows: { winui: { runtime: { href: 'file:///c:/app/winui' } } } });
// @ts-expect-error the folder is named
void run('app.ts', { windows: { winui: {} } });
const version: number = protocolVersion();
async function session(): Promise<boolean> {
  const s: Session = await open({ href: 'file:///app.ts' });
  await s.act({ cmd: 'click', label: '+1' });
  const errors: number = s.errors;
  const quit: boolean = await s.act({ cmd: 'quit' });
  await s.close();
  return quit && errors === 0;
}
const fromBun: Promise<bun.Session> = bun.open('app.ts');
async function reload(): Promise<boolean> {
  const dev = devMode({ pinned: ['src/terminal/**'], loadTimeoutMs: 1000 });
  void run('app.ts', { dev });
  const s: Session = await open('app.ts', { dev: bunDev.devMode() });
  const client = devClient(dev.handle, { rights: ['read', 'replace'] });
  client.on('error', (e) => e.at?.line.toFixed());
  const { digest } = await client.status();
  const result: DevResult = await client.apply(changeSetFromFiles('.', ['app.ts'], { base: digest! }));
  try {
    await client.revert('lastGood');
    // @ts-expect-error there is no such version
    await client.revert('newest');
  } catch (e) {
    if (e instanceof DevRefusal) return e.code === 'notRunning';
  }
  return result.outcome === 'applied' && s.errors === 0;
}
void reload;
// @ts-expect-error a right has a name
devMode({ rights: ['write'] });
// @ts-expect-error run takes a path or URL
run(42);
// @ts-expect-error a driver command needs its cmd
void open('a.ts').then((s) => s.command({ label: 'x' }));
declare const native: MainNative;
void native.closeHandle;
void code; void version; void session; void fromBun;
`,
  );
  const result = spawnSync(process.execPath, [tsc, '-p', dir], { encoding: 'utf8' });
  if (result.status !== 0) {
    console.error(result.stdout + result.stderr);
    process.exit(1);
  }
  console.log('host package declarations typecheck under NodeNext (@able.online/aluminium-node, @able.online/aluminium-bun)');
} finally {
  rmSync(dir, { recursive: true, force: true });
}
