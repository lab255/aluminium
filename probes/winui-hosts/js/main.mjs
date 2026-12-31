// node main.mjs <library> <runtime folder> <route> <sessions>, or bun.
// The library runs on the main thread and blocks it, as Aluminium's hosts do.
// Other people's native modules are loaded before, meanwhile and after.
import { createRequire } from "node:module";
import { Worker } from "node:worker_threads";

const [library, runtime, route, sessions] = process.argv.slice(2);
const require = createRequire(import.meta.url);
const say = (name, value) => console.log(`RESULT ${name}: ${value}`);
say("host", `${process.execPath} ${process.versions.bun ?? process.version}`);

say("native module before", require("@node-rs/crc32").crc32("before"));

let run, end;
if (process.versions.bun) {
  const { dlopen, ptr } = await import("bun:ffi");
  const { symbols } = dlopen(library, {
    wh1_run: { args: ["ptr", "ptr", "u32"], returns: "i32" },
    wh1_end: { args: ["ptr", "ptr"], returns: "i32" },
  });
  const text = (s) => Buffer.from(`${s}\0`);
  run = (folder, name, n) => {
    const [a, b] = [text(folder), text(name)];
    return symbols.wh1_run(ptr(a), ptr(b), n);
  };
  end = (folder, name) => {
    const [a, b] = [text(folder), text(name)];
    return symbols.wh1_end(ptr(a), ptr(b));
  };
} else {
  const addon = { exports: {} };
  process.dlopen(addon, library);
  ({ run, end } = addon.exports);
}

// sharp has a DLL of its own beside its addon (libvips): it is found only
// while the search for DLLs is as the host left it.
const worker = new Worker(new URL("./worker.mjs", import.meta.url));
const next = () => new Promise((done, fail) => {
  worker.once("message", done);
  worker.once("error", fail);
});
await next();
const meanwhile = next();
worker.postMessage("go");

let failed = 0;
for (let n = 1; n <= Number(sessions); n++) {
  failed += run(runtime, route, n);
  // The host's own loop between two apps.
  await new Promise((done) => setTimeout(done, 200));
}
say("native module meanwhile", await meanwhile);
say("native module after", require("@node-rs/bcrypt").hashSync("after", 4).length);
await worker.terminate();
await new Promise((done) => setTimeout(done, 300));
say("the host's loop goes on", true);
say("failed", failed);
process.on("exit", (code) => {
  if (route.includes("-keep") && !route.includes("-noend")) end(runtime, route);
  console.log(`RESULT exit: ${code}`);
});
process.exitCode = failed === 0 ? 0 : 1;
if (route.includes("-exit")) process.exit();
