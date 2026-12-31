#!/usr/bin/env node
// What the staged libraries of a platform need of the system, as Markdown for
// a release's summary; it fails if that is more than docs/TYPESCRIPT.md says.
//   node packages/scripts/needs.mjs <key>
import { execFileSync } from 'node:child_process';
import { readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { PLATFORMS } from '../aluminium-ts/host/platform.js';
import { OLDEST_MACOS, newerThan } from '../../.github/scripts/macos-oldest.mjs';
import { HOSTS } from './stage.mjs';

/** The oldest system that each library is for. */
export const OLDEST = { macos: OLDEST_MACOS, glibc: '2.35' };

export function compare(a, b) {
  const [x, y] = [a, b].map((v) => v.split('.').map(Number));
  for (let i = 0; i < Math.max(x.length, y.length); i++) if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) - (y[i] ?? 0);
  return 0;
}

/** The names of the DLLs that a PE file loads at its start. */
export function dlls(bytes) {
  const pe = bytes.readUInt32LE(0x3c);
  const sections = bytes.readUInt16LE(pe + 6);
  const optional = pe + 24;
  const directory = optional + (bytes.readUInt16LE(optional) === 0x20b ? 112 : 96) + 8;
  const table = optional + bytes.readUInt16LE(pe + 20);
  const at = (rva) => {
    for (let i = 0; i < sections; i++) {
      const s = table + i * 40;
      const [size, start, raw] = [bytes.readUInt32LE(s + 8), bytes.readUInt32LE(s + 12), bytes.readUInt32LE(s + 20)];
      if (rva >= start && rva < start + size) return rva - start + raw;
    }
    throw new Error(`no section has ${rva}`);
  };
  const names = [];
  for (let entry = at(bytes.readUInt32LE(directory)); ; entry += 20) {
    const name = bytes.readUInt32LE(entry + 12);
    if (name === 0) return names;
    const from = at(name);
    names.push(bytes.toString('latin1', from, bytes.indexOf(0, from)));
  }
}

function needs(file, os) {
  const tool = (command, ...args) => execFileSync(command, [...args, file], { encoding: 'utf8', maxBuffer: 1 << 28 });
  if (os === 'darwin') {
    const oldest = /minos (\S+)/.exec(tool('otool', '-l'))[1];
    if (compare(oldest, OLDEST.macos) > 0) throw new Error(`${file} needs macOS ${oldest}`);
    const newer = newerThan(OLDEST.macos, file);
    if (newer.length) throw new Error(`${file} does not load on macOS ${OLDEST.macos}: ${newer.join(', ')}`);
    const signed = /Signature=(\S+)/.exec(execFileSync('sh', ['-c', 'codesign -dv "$1" 2>&1 || true', 'sh', file], { encoding: 'utf8' }))?.[1] ?? 'none';
    return `macOS ${oldest}; signature: ${signed}`;
  }
  if (os === 'linux') {
    const glibc = [...tool('objdump', '-T').matchAll(/GLIBC_([\d.]+)/g)].map((m) => m[1]).sort(compare).at(-1);
    if (compare(glibc, OLDEST.glibc) > 0) throw new Error(`${file} needs glibc ${glibc}`);
    return `glibc ${glibc}; ${[...tool('objdump', '-p').matchAll(/NEEDED\s+(\S+)/g)].map((m) => m[1]).join(' ')}`;
  }
  const names = dlls(readFileSync(file));
  const runtime = names.filter((n) => /^(vcruntime|msvcp|ucrtbased)/i.test(n));
  if (runtime.length) throw new Error(`${file} needs ${runtime.join(', ')}, which Windows does not bring`);
  return names.join(' ');
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const platform = PLATFORMS.find((p) => p.key === process.argv[2]);
  if (!platform) throw new Error('usage: needs.mjs <platform key>');
  for (const host of HOSTS) {
    const file = fileURLToPath(new URL(`../${join(host.dir, 'npm', platform.key, host.file(platform.os)).replaceAll('\\', '/')}`, import.meta.url));
    console.log(`- \`${host.dir}\` ${platform.key}: ${(statSync(file).size / 1e6).toFixed(1)} MB; ${needs(file, platform.os)}`);
  }
}
