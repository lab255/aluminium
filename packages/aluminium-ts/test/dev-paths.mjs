// Run the Windows Bun loader in a Node child. Stop at registration so the
// test can inspect the actual imports without a Windows filesystem.
import assert from 'node:assert/strict';
import { syncBuiltinESMExports } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

path.sep = '\\';
path.dirname = path.win32.dirname;
syncBuiltinESMExports();

let search, name, contents;
const registered = new Error('registered');
globalThis.Bun = {
  fileURLToPath,
  Transpiler: class {
    scanImports(code) {
      return Array.from(code.matchAll(/import "([^"]+)"/g), ([, path]) => ({ path }));
    }
  },
  resolveSync(specifier, dir) {
    assert.equal(specifier, 'lib');
    search = dir;
    return '\\\\?\\C:\\lib\\index.js';
  },
  plugin({ setup }) {
    setup({
      module(id, load) {
        name = id;
        contents = load().contents;
        throw registered;
      },
    });
  },
};
const { devHost } = await import('../host/dev.js');
for (const [root, plain] of [
  ['\\\\?\\C:\\alu dev', 'C:\\alu dev'],
  ['\\\\?\\UNC\\server\\share\\app', '\\\\server\\share\\app'],
]) {
  for (const end of ['.ts', '.tsx']) {
    // One pin just fits MAX_PATH, the other needs the verbatim prefix.
    const pin = '\\pinned\\' + 'a'.repeat(259 - plain.length - '\\pinned\\.ts'.length) + '.ts';
    const pins = { './pin': pin, './long': pin.replace('.ts', 'x.ts'), './device': '\\pinned\\aux.ts' };
    const text = 'import "./pin"; import "./long"; import "./device"; import "lib"; work();';
    const host = await devHost({
      root,
      entry: 'app' + end,
      aluminium: import.meta.url,
      adapter: import.meta.url,
      ask({ type, specifier }) {
        if (type === 'source') return { text };
        assert.equal(type, 'resolve');
        return { file: root + pins[specifier] };
      },
    });
    await assert.rejects(host.load(1), (error) => error === registered);
    assert.equal(search, plain);
    assert.equal(host.root, plain + '\\');
    assert.equal(name, plain + '\\app.alu-g1' + end);
    const files = [plain + pin, root + pins['./long'], root + pins['./device'], 'C:\\lib\\index.js'];
    assert.equal(contents, files.map((file) => 'import ' + JSON.stringify(file) + '; ').join('') + 'work();');
    const position = { file: name, line: 1, column: contents.indexOf('work') + 1 };
    assert.deepEqual(host.failure({ position }).at, { path: 'app' + end, line: 1, column: text.indexOf('work') + 1 });
    // The frame of a stack, as dev.js reads it: its column is that on disk.
    assert.equal(host.mapStack(`    at f (${name}:1:${position.column})`), `    at f (${name}:1:${text.indexOf('work') + 1})`);
  }
}
