// Runtime globals for the QuickJS host: `console`, the timer functions, and
// the host object the `aluminium` module talks to. Evaluated as a classic
// script once per engine, before any module. Node and Bun provide console
// and timers natively and install their own host, so this file is
// QuickJS-only.
//
// The private host functions it uses are captured here and removed from
// globalThis, so app code cannot reach them:
//
//   __alu_print(stream, text)        stream 1 = stdout, 2 = stderr
//   __alu_map_stack(stack)           rewrite frames to TypeScript positions
//   __alu_timer_start(id, ms, repeat)
//   __alu_timer_stop(id)
//   __alu_timer_install(count, reset)
//                                    count() and reset() for introspection
//                                    and teardown
//   __alu_host_send(json)            an Op[] batch, as JSON
//   __alu_host_report(context, error)
//   __alu_host_attach(loaded, start, dispatch, stop, capabilities)
//   __alu_platform                   whose keyboard it has
//   __alu_host_teardown()            the app's last window closed
(() => {
  'use strict';
  const g = globalThis;
  const print = g.__alu_print;
  const mapStack = g.__alu_map_stack;
  const timerStart = g.__alu_timer_start;
  const timerStop = g.__alu_timer_stop;
  const timerInstall = g.__alu_timer_install;
  const hostSend = g.__alu_host_send;
  const hostReport = g.__alu_host_report;
  const hostAttach = g.__alu_host_attach;
  const hostTeardown = g.__alu_host_teardown;
  const platform = g.__alu_platform;
  for (const name of [
    '__alu_print',
    '__alu_map_stack',
    '__alu_timer_start',
    '__alu_timer_stop',
    '__alu_timer_install',
    '__alu_host_send',
    '__alu_host_report',
    '__alu_host_attach',
    '__alu_host_teardown',
    '__alu_platform',
  ]) {
    delete g[name];
  }

  // The host the `aluminium` module sends op batches to (index.js documents
  // the interface).
  Object.defineProperty(g, Symbol.for('aluminium.host'), {
    value: Object.freeze({
      send: (batch) => hostSend(String(batch)),
      report: (context, error) => hostReport(String(context), error),
      attach: ({ loaded, start, dispatch, stop, capabilities }) => hostAttach(loaded, start, dispatch, stop, capabilities),
      platform,
      teardown: () => hostTeardown(),
    }),
    writable: false,
    configurable: false,
    enumerable: false,
  });

  // -------------------------------------------------------------------------
  // Value formatting, close to Node's util.inspect for common values.

  const MAX_DEPTH = 2;
  const MAX_ITEMS = 100;

  function quote(s) {
    return `'${s.replace(/\\/g, '\\\\').replace(/'/g, "\\'").replace(/\n/g, '\\n')}'`;
  }

  function formatError(e) {
    let head;
    try {
      head = String(e);
    } catch {
      head = 'Error';
    }
    const stack = typeof e.stack === 'string' ? mapStack(e.stack).replace(/\s+$/, '') : '';
    return stack ? `${head}\n${stack}` : head;
  }

  function key(k) {
    return /^[A-Za-z_$][\w$]*$/.test(k) ? k : quote(k);
  }

  function inspect(value, depth, seen) {
    switch (typeof value) {
      case 'string':
        return depth === 0 ? value : quote(value);
      case 'number':
        return Object.is(value, -0) ? '-0' : String(value);
      case 'bigint':
        return `${value}n`;
      case 'boolean':
      case 'undefined':
        return String(value);
      case 'symbol':
        return value.toString();
      case 'function':
        return value.name ? `[Function: ${value.name}]` : '[Function (anonymous)]';
    }
    if (value === null) return 'null';
    if (value instanceof Error) return formatError(value);
    if (seen.includes(value)) return '[Circular]';
    if (value instanceof Date) {
      return Number.isNaN(value.getTime()) ? 'Invalid Date' : value.toISOString();
    }
    if (value instanceof RegExp) return String(value);
    if (value instanceof Promise) return 'Promise { <unknown> }';
    if (value instanceof WeakMap) return 'WeakMap { <items unknown> }';
    if (value instanceof WeakSet) return 'WeakSet { <items unknown> }';

    const nested = depth + 1;
    const inner = (v) => inspect(v, nested, seen.concat([value]));
    const list = (open, items, close, prefix) => {
      if (items.length === 0) return `${prefix}${open}${close}`;
      return `${prefix}${open} ${items.join(', ')} ${close}`;
    };
    const limited = (items, total) =>
      total > MAX_ITEMS ? items.concat([`... ${total - MAX_ITEMS} more items`]) : items;

    if (Array.isArray(value)) {
      if (depth > MAX_DEPTH) return '[Array]';
      const items = value.slice(0, MAX_ITEMS).map(inner);
      return list('[', limited(items, value.length), ']', '');
    }
    if (value instanceof Map) {
      if (depth > MAX_DEPTH) return '[Map]';
      const items = [];
      for (const [k, v] of value) {
        if (items.length >= MAX_ITEMS) break;
        items.push(`${inner(k)} => ${inner(v)}`);
      }
      return list('{', limited(items, value.size), '}', `Map(${value.size}) `);
    }
    if (value instanceof Set) {
      if (depth > MAX_DEPTH) return '[Set]';
      const items = [];
      for (const v of value) {
        if (items.length >= MAX_ITEMS) break;
        items.push(inner(v));
      }
      return list('{', limited(items, value.size), '}', `Set(${value.size}) `);
    }
    if (ArrayBuffer.isView(value) && !(value instanceof DataView)) {
      const name = value.constructor.name;
      const items = Array.from(value.slice(0, MAX_ITEMS), (v) => inspect(v, nested, seen));
      return list('[', limited(items, value.length), ']', `${name}(${value.length}) `);
    }

    const proto = Object.getPrototypeOf(value);
    const ctor = proto && proto.constructor && proto.constructor.name;
    const prefix = proto === null ? '[Object: null prototype] ' : ctor && ctor !== 'Object' ? `${ctor} ` : '';
    if (depth > MAX_DEPTH) return `[${ctor || 'Object'}]`;
    const keys = Object.keys(value);
    const items = keys.slice(0, MAX_ITEMS).map((k) => {
      let v;
      try {
        v = value[k];
      } catch (e) {
        return `${key(k)}: [Getter threw ${String(e)}]`;
      }
      return `${key(k)}: ${inner(v)}`;
    });
    return list('{', limited(items, keys.length), '}', prefix);
  }

  /** Node-style formatting: printf-like specifiers, then the rest inspected. */
  function format(args) {
    if (args.length === 0) return '';
    let rest = args;
    let out = '';
    if (typeof args[0] === 'string' && args[0].includes('%')) {
      let i = 1;
      out = args[0].replace(/%([sdifjoOc%])/g, (match, spec) => {
        if (spec === '%') return '%';
        if (i >= args.length) return match;
        const arg = args[i++];
        switch (spec) {
          case 's':
            return typeof arg === 'string' ? arg : inspect(arg, 1, []);
          case 'd':
          case 'i': {
            if (typeof arg === 'bigint') return `${arg}n`;
            const n = Number(arg);
            return String(spec === 'i' ? Math.trunc(n) : n);
          }
          case 'f':
            return String(Number(arg));
          case 'j':
            try {
              return JSON.stringify(arg);
            } catch {
              return '[Circular]';
            }
          case 'c':
            return '';
          default:
            return inspect(arg, 1, []);
        }
      });
      rest = args.slice(i);
      if (rest.length === 0) return out;
      out += ' ';
    }
    return out + rest.map((a) => inspect(a, 0, [])).join(' ');
  }

  // -------------------------------------------------------------------------
  // console

  let indent = '';
  const emit = (stream, args) => {
    const text = format(args);
    print(stream, indent ? text.replace(/^/gm, indent) : text);
  };
  const counts = new Map();
  const timers = new Map();
  const now = () => (typeof performance === 'object' ? performance.now() : Date.now());
  const label = (l) => (l === undefined ? 'default' : String(l));

  const console = {
    log: (...args) => emit(1, args),
    info: (...args) => emit(1, args),
    debug: (...args) => emit(1, args),
    warn: (...args) => emit(2, args),
    error: (...args) => emit(2, args),
    dir: (value) => emit(1, [value]),
    table: (...args) => emit(1, args),
    trace: (...args) => {
      const stack = mapStack(new Error().stack || '')
        .split('\n')
        .slice(1) // this frame
        .join('\n')
        .replace(/\s+$/, '');
      const message = args.length ? `Trace: ${format(args)}` : 'Trace';
      print(2, (indent + message + (stack ? `\n${stack}` : '')).replace(/\n/g, `\n${indent}`));
    },
    assert: (condition, ...args) => {
      if (condition) return;
      emit(2, args.length ? [`Assertion failed: ${format(args)}`] : ['Assertion failed']);
    },
    count: (l) => {
      const name = label(l);
      const n = (counts.get(name) || 0) + 1;
      counts.set(name, n);
      emit(1, [`${name}: ${n}`]);
    },
    countReset: (l) => {
      counts.delete(label(l));
    },
    time: (l) => {
      timers.set(label(l), now());
    },
    timeLog: (l, ...args) => {
      const name = label(l);
      if (!timers.has(name)) return emit(2, [`Timer '${name}' does not exist`]);
      emit(1, [`${name}: ${(now() - timers.get(name)).toFixed(3)}ms`, ...args]);
    },
    timeEnd: (l) => {
      const name = label(l);
      if (!timers.has(name)) return emit(2, [`Timer '${name}' does not exist`]);
      emit(1, [`${name}: ${(now() - timers.get(name)).toFixed(3)}ms`]);
      timers.delete(name);
    },
    group: (...args) => {
      if (args.length) emit(1, args);
      indent += '  ';
    },
    groupCollapsed: (...args) => console.group(...args),
    groupEnd: () => {
      indent = indent.slice(2);
    },
    clear: () => {},
  };
  Object.defineProperty(g, 'console', {
    value: console,
    writable: true,
    configurable: true,
    enumerable: false,
  });

  // -------------------------------------------------------------------------
  // Timers, backed by aluminium-core timers on the UI loop. Callbacks run on
  // the main thread between UI events, like a browser's.

  const pending = new Map();
  let nextId = 1;

  function schedule(name, callback, delay, args, repeat) {
    if (typeof callback !== 'function') {
      throw new TypeError(`${name}: the callback must be a function`);
    }
    const id = nextId++;
    pending.set(id, { callback, args, repeat });
    timerStart(id, Number(delay) || 0, repeat);
    return id;
  }

  function cancel(id) {
    const n = Number(id);
    if (pending.delete(n)) timerStop(n);
  }

  // fire(id): a core tick for timer `id`, delivered by the `aluminium`
  // module with the rest of its event batch.
  Object.defineProperty(g, Symbol.for('aluminium.timers'), {
    value: Object.freeze({
      fire(id) {
        const timer = pending.get(id);
        if (!timer) return;
        if (!timer.repeat) pending.delete(id);
        timer.callback(...timer.args);
      },
    }),
    writable: false,
    configurable: false,
    enumerable: false,
  });

  timerInstall(
    // count(): callbacks still held (introspection for embedders and tests).
    () => pending.size,
    // reset(): app teardown; release every callback and what it captured.
    () => pending.clear(),
  );

  const define = (name, value) =>
    Object.defineProperty(g, name, { value, writable: true, configurable: true, enumerable: false });
  define('setTimeout', function setTimeout(callback, delay, ...args) {
    return schedule('setTimeout', callback, delay, args, false);
  });
  define('setInterval', function setInterval(callback, delay, ...args) {
    return schedule('setInterval', callback, delay, args, true);
  });
  define('clearTimeout', function clearTimeout(id) {
    cancel(id);
  });
  define('clearInterval', function clearInterval(id) {
    cancel(id);
  });
})();
