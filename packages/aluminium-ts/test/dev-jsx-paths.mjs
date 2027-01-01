// The Windows Node loader with a `.tsx` file, on any system: where its compiler
// is looked for, and the places in its errors. The compiler is a stand-in.
import assert from 'node:assert/strict';
import module, { syncBuiltinESMExports } from 'node:module';
import path from 'node:path';
import url from 'node:url';

// As Rust writes the root, and as Node can look for a package from there.
const [root, plain] = process.argv[2] === 'UNC'
  ? ['\\\\?\\UNC\\server\\share\\alu dév', '\\\\server\\share\\alu dév']
  : ['\\\\?\\C:\\alu dév', 'C:\\alu dév'];
const TEXT = "interface Far {\n}\nthrow new Error('far');\n";
const compiled = { code: "throw new Error('far');\n", map: { version: 3, names: [], sources: ['app.tsx'], mappings: 'AAEA,MAAM' }, errors: [] };
const broken = { code: '', map: compiled.map, errors: [{ severity: 'Error', message: 'Unexpected token', labels: [{ start: TEXT.indexOf("'far'") }] }] };

const { pathToFileURL, fileURLToPath } = url;
url.pathToFileURL = (file) => pathToFileURL(file, { windows: true });
url.fileURLToPath = (href) => fileURLToPath(href, { windows: true });
path.sep = '\\';
path.dirname = path.win32.dirname;
let from;
let answer = compiled;
let react = false; // whether the app has our package for it
module.createRequire = (file) => {
  from = file;
  const resolve = (name) => {
    if (name === 'oxc-transform' || react) return `${plain}\\node_modules\\${name.replaceAll('/', '\\')}`;
    throw new Error(`no ${name}`);
  };
  return Object.assign(() => ({ transformSync: () => answer }), { resolve });
};
syncBuiltinESMExports();

const { devHost } = await import('../host/dev.js');
const host = await devHost({
  root,
  entry: 'src/app.tsx',
  aluminium: 'file:///C:/aluminium/index.js',
  adapter: 'file:///C:/aluminium/host.js',
  ask: () => ({ text: TEXT }),
});
const error = await host.load(1).then(() => assert.fail('it loaded'), (e) => e);
assert.equal(error.message, 'far', error.stack);
assert.equal(from, `${plain}\\src\\app.tsx`);
assert.match(error.stack, /app\.tsx\?alu-gen=1:1:7/, 'the place in the code that was compiled');
const base = process.argv[2] === 'UNC' ? 'file://server/share' : 'file:///C:';
assert.ok(host.mapStack(error.stack).includes(`${base}/alu%20d%C3%A9v/src/app.tsx?alu-gen=1:3:7`), host.mapStack(error.stack));
answer = broken;
const syntax = await host.load(2).catch((e) => e);
assert.deepEqual(host.failure(syntax).at, { path: 'src/app.tsx', line: 3, column: 17 });

// With React the module is told to refresh.js by its name with `/`, and the files of
// React are known by both of the ways that a stack may name them.
react = true;
answer = compiled;
const { compileForRefresh, enginesOf } = await import('../host/jsx.js');
const file = `${plain}\\src\\app.tsx`;
const { code } = compileForRefresh(file, 'src/app.tsx', 3, TEXT);
assert.ok(code.startsWith(compiled.code) && code.includes('(type, "src/app.tsx " + id, 3)'), code);
const at = '\\node_modules\\@able.online\\aluminium-react\\';
assert.deepEqual(enginesOf(file).slice(0, 2), [plain + at, `${base}/alu%20d%C3%A9v${at.replaceAll('\\', '/')}`]);
