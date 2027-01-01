// bun:ffi bindings to the Aluminium C ABI (crates/aluminium-capi,
// include/aluminium.h). The library comes from the @able.online/aluminium-bun-<platform>
// package npm installed, a binary staged in npm/<platform>/, or a Cargo
// build in the repository's target/; ALUMINIUM_CAPI_LIB names a file.
// Loaded once per thread; every thread gets the same library image.

import { CString, dlopen, ptr, toArrayBuffer } from 'bun:ffi';
import { bunFault, findNativeLibrary, loadFailure, cdylibName } from './host.js';

const FORMAT_JSON = 1;
const STATUS = ['Ok', 'NullPointer', 'InvalidArgument', 'Decode', 'Op', 'Closed', 'WrongThread', 'Backend', 'Panic'];
export const OK = 0;
const BACKEND = 7;
export const CLOSED = 5;

/** The functions of the C ABI that every build of the library has. */
const FUNCTIONS = {
  alu_protocol_version: { args: [], returns: 'u32' },
  alu_last_error: { args: ['ptr', 'usize'], returns: 'usize' },
  alu_app_new: { args: ['u32', 'ptr'], returns: 'i32' },
  alu_backend_capabilities: { args: ['u32', 'ptr', 'usize', 'ptr'], returns: 'i32' },
  alu_handle_capabilities: { args: ['ptr', 'ptr', 'usize', 'ptr'], returns: 'i32' },
  alu_app_free: { args: ['ptr'], returns: 'i32' },
  alu_app_handle: { args: ['ptr', 'ptr'], returns: 'i32' },
  alu_app_apply: { args: ['ptr', 'ptr', 'usize'], returns: 'i32' },
  alu_app_set_event_callback: { args: ['ptr', 'function', 'ptr'], returns: 'i32' },
  alu_app_run: { args: ['ptr', 'u32'], returns: 'i32' },
  alu_winui_check: { args: ['ptr'], returns: 'i32' },
  alu_winui_stage: { args: ['ptr'], returns: 'i32' },
  alu_winui_prepare: { args: ['ptr'], returns: 'i32' },
  alu_winui_end: { args: ['i32'], returns: 'i32' },
  alu_app_drive_headless: { args: ['ptr', 'ptr'], returns: 'i32' },
  alu_driver_command: { args: ['ptr', 'ptr', 'usize', 'ptr', 'ptr'], returns: 'i32' },
  alu_driver_free: { args: ['ptr'], returns: 'i32' },
  alu_handle_post: { args: ['ptr', 'ptr', 'usize'], returns: 'i32' },
  alu_handle_quit: { args: ['ptr'], returns: 'i32' },
  alu_handle_free: { args: ['ptr'], returns: 'i32' },
};

let lib = null;
let libPath = null;

function open() {
  if (lib) return lib;
  const fault = bunFault(process.versions.bun);
  if (fault) throw new Error(fault);
  const path = findNativeLibrary({
    env: 'ALUMINIUM_CAPI_LIB',
    scope: '@able.online/aluminium-bun',
    file: cdylibName('aluminium_capi'),
    stem: 'aluminium_capi',
    packageUrl: import.meta.url,
  });
  libPath = path;
  try {
    lib = dlopen(path, FUNCTIONS).symbols;
  } catch (e) {
    throw loadFailure(e, path);
  }
  return lib;
}

const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** The calling thread's last error message. */
function lastError() {
  const c = open();
  const len = Number(c.alu_last_error(null, 0));
  const buf = new Uint8Array(len + 1);
  c.alu_last_error(buf, buf.length);
  return decoder.decode(buf.subarray(0, len));
}

/** Throw for a status other than Ok. */
export function check(status, what) {
  if (status !== OK) {
    throw new Error(`aluminium: ${what} failed (${STATUS[status] ?? status}): ${lastError()}`);
  }
}

/** A pointer written by the library through an out-parameter. */
function outPointer(call) {
  const out = new BigUint64Array(1);
  call(ptr(out));
  return Number(out[0]);
}

/** Text the library writes into a buffer, whose length it says. */
function sized(what, call) {
  const len = new BigUint64Array(1);
  check(call(null, 0, ptr(len)), what);
  const buf = new Uint8Array(Number(len[0]) + 1);
  check(call(buf, buf.length, ptr(len)), what);
  return decoder.decode(buf.subarray(0, Number(len[0])));
}

/** UTF-8 bytes of `text`, and their length (an empty batch is fine). */
function bytes(text) {
  const b = encoder.encode(text);
  return [b.length ? b : null, b.length];
}

/** `text` with a NUL at its end, for a C string. */
const cstring = (text) => encoder.encode(`${text}\0`);

/** The dev functions, which a library may be built without. */
let devLib = null;

function openDev() {
  if (devLib) return devLib;
  open();
  const functions = {
    alu_dev_new: { args: ['ptr'], returns: 'u32' },
    alu_dev_free: { args: ['u32'], returns: 'void' },
    alu_dev_bind: { args: ['u32', 'ptr', 'ptr', 'ptr'], returns: 'i32' },
    alu_dev_ask: { args: ['u32', 'ptr'], returns: 'ptr' },
    alu_dev_reply: { args: ['u32', 'ptr'], returns: 'i32' },
    alu_dev_stopped: { args: ['u32'], returns: 'i32' },
    alu_dev_client_new: { args: ['u32', 'u32'], returns: 'u32' },
    alu_dev_client_send: { args: ['u32', 'ptr'], returns: 'i32' },
    alu_dev_client_receive: { args: ['u32', 'u32'], returns: 'ptr' },
    alu_dev_client_free: { args: ['u32'], returns: 'void' },
    alu_dev_string_free: { args: ['ptr'], returns: 'void' },
  };
  try {
    devLib = dlopen(libPath, functions).symbols;
  } catch {
    throw new Error('this build of the native library has no dev mode (the Cargo feature `dev`)');
  }
  return devLib;
}

/** Read a string that a dev function returned, and free it. */
function taken(pointer) {
  const text = new CString(pointer).toString();
  openDev().alu_dev_string_free(pointer);
  return text;
}

/** What a function returned, or its error if that is null. */
function found(pointer, what) {
  if (!pointer) throw new Error(`aluminium: ${what} failed: ${lastError()}`);
  return pointer;
}

/** Decode `len` bytes at `pointer` (copied, so the library may free them). */
export function readUtf8(pointer, len) {
  const n = Number(len);
  return n === 0 ? '' : decoder.decode(new Uint8Array(toArrayBuffer(pointer, 0, n)).slice());
}

export const capi = {
  protocolVersion: () => open().alu_protocol_version(),
  newApp() {
    const c = open();
    let status;
    const app = outPointer((p) => (status = c.alu_app_new(FORMAT_JSON, p)));
    check(status, 'alu_app_new');
    const handle = outPointer((p) => (status = c.alu_app_handle(app, p)));
    check(status, 'alu_app_handle');
    return { app, handle };
  },
  /** What the backend `backend` will declare, as JSON. */
  backendCapabilities: (backend) =>
    sized('alu_backend_capabilities', (buf, cap, len) => open().alu_backend_capabilities(backend, buf, cap, len)),
  /** What the backend of a running app declared, as JSON, on its thread. */
  handleCapabilities: (handle) =>
    sized('alu_handle_capabilities', (buf, cap, len) => open().alu_handle_capabilities(handle, buf, cap, len)),
  apply(app, json) {
    const [b, n] = bytes(json);
    check(open().alu_app_apply(app, b, n), 'alu_app_apply');
  },
  setEventCallback: (app, callback) => check(open().alu_app_set_event_callback(app, callback, null), 'alu_app_set_event_callback'),
  run: (app, backend) => check(open().alu_app_run(app, backend), 'alu_app_run'),
  /** What is wrong with the WinUI runtime in `folder`, or null. */
  winuiCheck(folder) {
    const status = open().alu_winui_check(cstring(folder));
    if (status === BACKEND) return lastError();
    check(status, 'alu_winui_check');
    return null;
  },
  /** Fill a folder with the runtime; the error is for the user. */
  winuiStage(options) {
    const status = open().alu_winui_stage(cstring(options));
    if (status === BACKEND) throw new Error(lastError());
    check(status, 'alu_winui_stage');
  },
  winuiPrepare: (folder) => check(open().alu_winui_prepare(cstring(folder)), 'alu_winui_prepare'),
  winuiEnd: (code) => check(open().alu_winui_end(code), 'alu_winui_end'),
  free: (app) => check(open().alu_app_free(app), 'alu_app_free'),
  driveHeadless(app) {
    const c = open();
    let status;
    const driver = outPointer((p) => (status = c.alu_app_drive_headless(app, p)));
    check(status, 'alu_app_drive_headless');
    return driver;
  },
  driverCommand(driver, json) {
    const [b, n] = bytes(json);
    const out = new BigUint64Array(2);
    // out[0]: the result pointer, out[1]: its length.
    const status = open().alu_driver_command(driver, b, n, ptr(out), ptr(out, 8));
    check(status, 'alu_driver_command');
    return readUtf8(Number(out[0]), out[1]);
  },
  driverFree: (driver) => check(open().alu_driver_free(driver), 'alu_driver_free'),
  /** Post a batch from any thread; false once the app is over. */
  post(handle, json) {
    const [b, n] = bytes(json);
    const status = open().alu_handle_post(handle, b, n);
    if (status === CLOSED) return false;
    check(status, 'alu_handle_post');
    return true;
  },
  /** End the app from any thread, without asking its windows; false once it is over. */
  quit(handle) {
    const status = open().alu_handle_quit(handle);
    if (status === CLOSED) return false;
    check(status, 'alu_handle_quit');
    return true;
  },
  devNew: (options) => found(openDev().alu_dev_new(cstring(options)), 'alu_dev_new'),
  devFree: (dev) => openDev().alu_dev_free(dev),
  devBind(dev, app, link) {
    const c = openDev();
    let status;
    const out = outPointer((p) => (status = c.alu_dev_bind(dev, app, cstring(link), p)));
    check(status, 'alu_dev_bind');
    return taken(out);
  },
  devAsk: (dev, json) => taken(found(openDev().alu_dev_ask(dev, cstring(json)), 'alu_dev_ask')),
  devReply: (dev, json) => check(openDev().alu_dev_reply(dev, cstring(json)), 'alu_dev_reply'),
  devStopped: (dev) => check(openDev().alu_dev_stopped(dev), 'alu_dev_stopped'),
  devClientNew: (dev, rights) => found(openDev().alu_dev_client_new(dev, rights), 'alu_dev_client_new'),
  devClientSend: (client, json) => check(openDev().alu_dev_client_send(client, cstring(json)), 'alu_dev_client_send'),
  /** The next message, or null; it does not wait. */
  devClientReceive(client) {
    const pointer = openDev().alu_dev_client_receive(client, 0);
    return pointer ? taken(pointer) : null;
  },
  devClientFree: (client) => openDev().alu_dev_client_free(client),
  handleFree: (handle) => check(open().alu_handle_free(handle), 'alu_handle_free'),
};
