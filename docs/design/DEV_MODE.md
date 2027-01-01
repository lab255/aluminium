# Dev mode and hot reload (DEV-1)

Status: design, 2026-12-26. Nothing here is built. Based on `w6/l2` (wire 20).
Appliance's needs (thread `thr_cgfatuwb78`, 2026-12-26) are requirements here
unless a section argues against one.

Every claim carries one of three marks:

- **[P]** proved by a probe on this machine (appendix A says how);
- **[R]** read in the code or the documents of this branch;
- **[A]** assumed, not tested.

## 1. The page for the owner

### What you will see

You run `alu dev app.ts` instead of `alu run app.ts`. The window opens as
usual. You save the file in your editor, and about a tenth of a second later
the window shows the new code. The window does not close, move, blink or come
to the front, and the app does not start again.

If the file you saved is broken (a typing mistake, an error while it starts, a
file that is only half written), nothing changes on screen. The last version
that worked keeps running, the error is printed in the terminal with file,
line and column, and a small notice appears in the window. The next good save
replaces it.

An agent, or Appliance, does the same without a file and without our watcher:
it hands over the new source as text, gets back "applied", "needs a restart"
or "failed" with the errors as data, can read the tree of widgets, and can go
back to the version before.

### What is kept over a reload

- The process, the windows (place, size, full screen, which one is in front).
- Every widget that is of the same kind and in the same place as before: with
  it the keyboard focus, the scroll position, text typed into a field, a web
  view's page and login, and a terminal's screen and scrollback.
- The values of the app's signals, as long as the line that creates each one
  was not edited. A counter that shows 7 still shows 7.
- Whatever the app puts in a `keep(...)` slot: a terminal's process, a
  connection, a running agent.

### What is not kept

- Timers, and anything that waits for an answer (an alert's `await`): the old
  code's are ended. An open dialog closes.
- State that lives in a view builder that is run again, and a signal whose
  creating line you edited: it starts from its new initial value. That is on
  purpose, so that a changed initial value is seen.
- Widgets after a place where you added or removed one, unless they have
  keys. A later phase matches them by the source line that creates them.
- Views inside table rows are built again.
- A change to code that is marked as not reloadable (the modules that own
  terminals, npm packages): the answer is "needs a restart", and nothing is
  changed until the restart.

### Decisions that are yours

| # | Decision | Recommendation |
|---|---|---|
| 1 | How to reload: restart the process; keep the core and patch the old tree; or replace single modules. | **Keep the core, run all of the app's own modules again, patch the tree** (§3). It kept all 251 widgets of the gallery in a probe. |
| 2 | What state survives by default. | **A signal keeps its value while its creating line is unchanged**; `{ reload: ... }` overrides it (§5). |
| 3 | Where an error shows. | Terminal, the result as data, and a notice in the window that never takes the focus. **No dialog** (§4). |
| 4 | Is dev mode inside the normal `alu` binary and the prebuilt libraries? | **Yes**, behind a Cargo feature that is on for them, because a shipped Appliance must be able to opt in. It can only be turned on by a call in the app's own code; no variable, argument or file does it (§9). A build without the feature has none of it. |
| 5 | New dependencies. | **`sha2` only** (digests). The watcher of `alu dev` polls; no `notify` (§7). |
| 6 | A mark while dev mode is on. | **" — dev" after the window title** by default; an app that draws its own mark says so (§9). |
| 7 | A good load whose code then fails while it draws. | **Stay on the new version and show the error** for `alu dev`; a driver may ask for `strict`, which goes back at once (§4). |
| 8 | An endless loop on Node or Bun. | **Report it and restart the process.** It cannot be stopped in place there; on QuickJS it can (§4). |
| 9 | One wire step (21) later for: a new root of a window, ending an alert from code, a "private" mark for screenshots. | **Yes, as phase D7**, after the parts that need no wire change (§14). |
| 10 | Order of the native platforms for clicking, typing and screenshots in a running app. | **macOS, then GTK, then Windows** (Appliance is on macOS first; the PC is not always free). |
| 11 | Restarting only the script and keeping the windows, for what a reload cannot do. | **Not now.** A restart is a process restart at the saved window frames. Revisit when Appliance has terminals in a host process of their own (§6). |

## 2. What is there today

Checked against the brief:

- No watching and no reload. `alu` has `run` and `build` **[R]**
  (`crates/alu/src/main.rs`).
- `run()` throws once the module has been evaluated **[R]** (`index.js`,
  `started`). The core itself takes `OpenWindow` at any time **[R]**
  (docs/BINDINGS.md); only the package refuses.
- Apps reach the core by op batches and event batches only **[R]**. On Node
  and Bun the app is in a worker and the main thread is blocked in the native
  loop **[R]** (`host/runner.js`: `native.run(app, headless)` blocks). On
  QuickJS everything is on the main thread **[R]**.
- `Dyn` patches by key, then by a form row's label, then by kind and order;
  keyed lists keep rows **[R]** (since W6-Q; by position before).
- `open(entry)` is a headless session, on Node and Bun **[R]**.
- Types are erased, never checked; errors are source-mapped on QuickJS
  **[R]**.

Corrections and additions:

1. **"No such access to a running native app" is half true.** All three
   native backends already have a driver that reads a widget back, performs
   an action and captures a window: `BackendTestDriver` in
   `aluminium-core/src/inspect.rs`, implemented by `MacosTestDriver`,
   `GtkTestDriver` and `Win32TestDriver` **[R]**. They are public, not
   test-only. But each owns its event loop (`pump`), so none can be asked from
   inside an app that runs its own loop. §6.6 reuses them.
2. **The reconciler and all handlers are in JavaScript**, in module-level
   state of `index.js` (`nodes`, `windows`, `nextNode`) **[R]**. Whoever
   patches the old tree needs that state: the new code has to run in the same
   JavaScript context as the old one, or get a copy of it.
3. **The core has no op to give a window a new root, to resize it, or to end
   an alert or file dialog** **[R]** (`tree/apply.rs`, `Op`). A root that
   stays the same kind of component is patched; another kind is not possible
   without closing the window (§3.4).
4. **Timers differ by host.** On QuickJS `setTimeout` is the core's timer, and
   one made during module evaluation starts when the app starts **[R]**. On
   Node and Bun it is the runtime's own, in the worker, and starts at once
   **[R]** (`worker.js` installs none).
5. **Bun ignores a query in a module URL.** `import('a.ts?gen=2')` gives the
   module of `a.ts` back **[P]** (Bun 1.3.14). The usual way to load a module
   twice does not work there; §3.3 has what does.
6. **There is no interrupt handler in the QuickJS host** **[R]** (no use of
   `set_interrupt_handler` in `aluminium-js`; rquickjs 0.15 has it). An
   endless loop in a script freezes `alu run` today.
7. **The headless `dump` lists the core's widgets, not the app's nodes**
   **[R]** (`aluminium_capi::driver::dump`). A source position belongs to a
   node; the tree of §6.5 has to join the two.

## 3. Reload

### 3.1 Three ways, compared

| | A. Restart the process | B. Keep the core, run the app's modules again, patch the tree | C. Replace single modules |
|---|---|---|---|
| Process, core | new | kept | kept |
| Windows | closed and opened (frame from `autosave` only) | kept | kept |
| Focus, scroll, typed text | lost; the app comes to the front | kept where kind and place hold | kept where kind and place hold |
| App state | lost | kept by the rule of §5 | kept in modules that were not replaced; lost in the others without any rule |
| Terminal grid and its history | lost | kept (the node is patched) | kept |
| Module identity | one copy | one copy per reload, the old one unreachable | old and new copies live together: two classes of one name, `instanceof` fails |
| Needs from app authors | nothing | nothing for the default | an "accept" protocol per module |
| Cost for the gallery | 190 ms to start, debug build, headless **[P]** | 9 ms of JavaScript, 615 ops **[P]** | less evaluation (5 ms at most **[P]**), the same patch |
| Cannot | keep anything | replace code it does not own | be made right without the author's help |

**Recommendation: B**, with A as the fallback when B answers "needs a
restart".

Why not C. An Aluminium app's views are built by closures that the root
captured. Replacing a module does not replace those closures, so the root has
to run again whatever module changed, and the only saving is evaluation time:
5.6 ms for the whole gallery **[P]**. Against that C leaves two copies of
classes alive and makes a timer's owner unknowable. What C is liked for, state
that survives, B gets from §5 and from pinned modules (§3.2), which are C's
one good idea in a form that cannot go half way: a pinned module is never
replaced.

### 3.2 Generations

A **version** is the app's source: a set of files as text. Version 0 is what
was on disk when the session started. A **generation** is one evaluation of a
version's modules.

Modules are of two kinds:

- **Reloadable:** the files under the session's root that are not pinned.
  Every one of them is evaluated again at every reload, also those that did
  not change. There is never a mix of old and new.
- **Pinned:** everything else: npm packages, files outside the root, the
  `aluminium` package, and what the app pins (`pinned: ['src/terminal/**']`).
  A pinned module is evaluated once. A change set that touches one is
  answered "needs a restart" and applied to nothing.

The default is a typed option: `root` (default: the entry file's directory)
and `pinned` (default: none besides the above).

### 3.3 Loading a generation, by host

The engine's input is source text (§6.2), so no host reads the app's files
through its own loader in dev mode.

| Host | How a reloadable module gets a new identity | How it gets its text |
|---|---|---|
| QuickJS | the resolver returns `path#g<n>` for a reloadable path; the source map is registered under the same name | the loader takes it from the version **[A]** (the same context loads a second file as a module after the first frame **[P]**; the versioned name is not tested) |
| Node ≥ 22.15 | `module.registerHooks`: `resolve` returns `file:///path?alu-gen=<n>`, and resolves `./x`, `./x.ts` itself, as QuickJS does; for `./x.js` beside an `x.ts` both say that `./x.ts` is there, as without dev mode (Bun finds the file) | `load` returns `{ format: 'module-typescript', source }` **[P]** on Node 26.14; Appliance's Node 24 **[A]** |
| Bun ≥ 1.2 | `delete require.cache[path]` for every reloadable path, then `import(path)` **[P]** | `Bun.plugin` `onLoad` returns `{ contents, loader: 'ts' }` **[P]** on Bun 1.3.14 |

As built in D1, Bun gets each version's modules as virtual ones under names of
their own (`list.alu-g3.ts`), with the names in their imports written out. That
moves the columns of what follows on the line, so every stack is mapped back
to the text on disk before anything is read off it: an error's place and what
a signal is known by (§5.1) are those of the file.

Old generations stay in the runtime's module map on Node (a leak of the
source size per reload; it ends with the process) **[A]**. QuickJS frees a
module when nothing refers to it **[A]**.

### 3.4 The reload, step by step

One reload is five steps. The first three touch nothing of the running app,
with the one exception of §4: a field that code sets on a kept object.

1. **Check.** The change set's base digest is the current version's, the
   paths are inside the root, no pinned module is touched. Else: `failed`
   (`staleBase`, `outsideRoot`) or `needsRestart` (`pinned`).
2. **Load.** The new generation's modules are linked and evaluated. ECMAScript
   parses the whole graph before it evaluates any of it, so a syntax error
   anywhere means no line ran. `run()` only declares windows. Timers the
   evaluation starts are held back. `keep()` returns what is kept, and its `bind` waits
   for the commit. Clean-ups the new code registers with `onReload` are
   collected. A throw, or no
   `run()`: the generation is dropped, its own clean-ups run, `failed`.
3. **Build.** State is carried over (§5). Each declared window is matched to
   an open one (by `key` in its options, else by the order of the `run()`
   calls), and its `root()` is called in a new reactive scope. This gives the
   new view tree as data; no op is sent. A throw: dropped as in step 2,
   `failed`.
4. **Commit**, in one turn, no event between: the old generation's kept values are
   unbound and its `onReload` clean-ups run; its window scopes are disposed; its timers are stopped; its
   pending requests are settled with `null`; its dialogs get `CloseDialog`.
   Then each window's old root node is patched with the new view by the same
   `patch` that `Dyn` uses, commands and toolbar are declared again, windows
   that are no longer declared are closed and new ones opened. Last, the new
   generation's `bind`s run. All ops go out as one batch, the first of a newer
   generation ([BINDINGS.md](../BINDINGS.md#when-an-op-is-refused)): of what the
   old code still had on its way the core keeps what builds the tree, and drops
   what would show or start something.
5. **Report.** The result (§6.3) with what was kept and what was not, and the
   times.

A prototype of steps 2 to 4, 60 lines added to a copy of `index.js`, gave
**[P]**, on Node with a host that records the batches:

| App | Nodes | Created or removed by a reload | Ops sent | Bytes | Load | Build | Commit |
|---|---|---|---|---|---|---|---|
| counter | 7 | 0 | 13 | 1,638 | 0.5 ms | 0.05 ms | 0.15 ms |
| gallery | 251 | 0 | 615 | 53,972 | 5.6 ms | 0.1 ms | 3.2 ms |

The 615 ops are every prop written again; the core drops a write that changes
nothing **[R]**. That these ops keep the native widgets is what `Dyn` relies
on today and what the suites test; the probe did not apply them to a mounted
window **[A]**.

When step 4 itself fails (a clean-up hook throws, or the engine's own code
does), the app may be half updated. The session then says so and stops
patching: the result is `needsRestart` (`commitFailed`), and every later
change set gets the same answer until the restart. Errors of the *new app
code* during the commit (a prop closure or a `Dyn` builder that throws) are
not that case: they are the app's ordinary runtime errors, the app is whole,
and they are reported with the result (§4).

**A root of another kind.** If the old root is a component and the new one is
a different component (a `ui.Page` became a `ui.NavigationSplit`), there is no
op to swap it. Until D7 (`SetWindowRoot`, a later wire version) the window is opened anew
and the old one closed, and the result names it under `remounted`.

**Window options.** Title, appearance, theme, commands and toolbar follow the
new code. Width and height do not move an open window (there is no op, and it
is what the user wants); the result lists them under `ignored`.

### 3.5 What is replaced and what stays

| Thing | Over a reload | Why, and what cannot be kept |
|---|---|---|
| Process, core, backend | stay | |
| Native windows: frame, full screen, order, focus | stay | no op touches them |
| Widgets of the same kind and place | stay, with focus, scroll and typed text | `patch` **[R]**; an input bound to a signal shows the signal (§5) |
| Widgets after an insertion or removal | stay; among several of one kind in a row only a key tells which one came or went | matching is by key, label, then order **[R]**; D3 adds matching by creating line for reloads |
| Rows of a `ui.Form`, cells of a `ui.Grid` | as any other widget | the core's rule **[R]** (W6-Q) |
| Panes of a split | by position | they are fixed for the native widget **[R]** |
| Menu bar and commands | replaced together (`SetCommands`) | an open menu is a snapshot **[R]**: it stays open; choosing one of its items does nothing and is logged |
| Toolbar | replaced; a search field keeps its text if its `id` is the same | today the rule also wants "the same signal" **[R]** (`shell.js`); the reload pass matches by `id` alone |
| Tray, status items | not reachable from TypeScript today **[R]** | for Rust see §12 |
| Timers | the old generation's are stopped | their callbacks are old code. See §3.6 for timers that belong to a kept resource |
| Pending alerts, file dialogs | the old promise resolves `null`; the native panel stays until the user answers, and the answer is dropped | no op ends them; D7 adds one |
| Dialogs (`showDialog`) | closed | their content was built by a handler that cannot run again |
| React content: state, controls, `<Dialog>` | stays; effects run again | React's root outlives the version (`outside` in `packages/aluminium-ts/index.js`) and renders the new code in the place of the old, after a trial render that shows nothing. [REACT.md](../REACT.md#dev-mode) |
| Toasts | stay; an action of an old toast does nothing | |
| Hosted cells (views in rows) | built again | the records are new objects, and a cell belongs to its record **[R]** |
| List and table: selection, scroll | stay **[A]** | selection is by key; whether sending `items` again resets anything is the first thing D1 tests |
| Cell grid: screen and history | stay | they are in the core, with the node **[R]**; see §3.6 |
| Web view: page, login | stay **[A]** | same widget; an unchanged `url` is a dropped write |
| Fonts | stay registered | process-wide **[R]** |
| Signals | by the rule of §5 | |

### 3.6 Terminals: who owns what

Appliance asked this squarely. Three things make a terminal, and each has one
owner:

| Part | Owner | Over a reload | Over a restart |
|---|---|---|---|
| The grid: cells on screen, scrollback, selection, cursor | the **core**, in the `CellGrid` node | kept, because the node is patched, not made anew | lost with the core |
| The emulator: parser state, modes, alternate screen, its own copy of the lines | the **app**, in a `keep()` slot, made by pinned code | kept: same object, same code | lost, unless the app keeps it in another process |
| The process (the pty and its child) | the **app**, in the same `keep()` slot or in a process of its own | kept | kept only in a process of its own |

Aluminium owns no process and no emulator, and should not start to: it has no
I/O under QuickJS, and a pty is Appliance's trade. What Aluminium guarantees
is the first row, and the slot that makes the other two rows possible:

```ts
import { keep, onReload, ui } from '@able.online/aluminium';
import { Session } from './terminal/session.ts';   // pinned: never reloaded

const grid = keep('term:1:grid', () => ui.CellGrid.handle());
const session = keep('term:1', () => new Session(), {
  dispose: (s) => s.kill(),
  // Runs at the commit, after the old version let go; what it returns is
  // how this version lets go.
  bind: (s) => {
    s.onOutput = (frame) => grid.update(frame);
    return () => { s.onOutput = null; };
  },
});
```

Rules that follow:

- **A kept object must not be made by reloadable code**, or it runs old code
  for ever. `Session` above is in a pinned module. Changing a pinned module is
  "needs a restart", which is the honest answer: its live objects cannot take
  new code.
- **Kept objects call into the app only through what `bind` sets.** A load
  (step 2) may not change a kept object: it is the running version's until
  the commit. `bind` runs in step 4, after the old version's unbinding and
  clean-ups, and at the first start when the app starts; a version that
  fails to start never binds, so the old one keeps its handlers. (The first
  draft of this section set the field at module level and cleared it in
  `onReload`. That is wrong both ways: the old clean-up cleared the new
  handler at the commit, and a failed load cleared the old one. Found in
  D1.)
- **What is checked of that rule.** Code will still write to a kept object at
  module level. In dev mode the package compares each kept object's own
  function-valued fields before and after a load, and reports one that
  changed, once, by name, with the advice to use `bind`. It puts nothing
  back: a kept transport may have set the field itself while the load
  waited, and nothing tells its function from one that the new code made
  (the coordinator's ruling in D1's second review; the draft before restored
  such fields, and so undid a transport's own update). `bind` is the
  contract. The words come once; the data come each time: the result of that
  load, `applied` or `failed`, has `keptChanged: ['connection.onTick']`.
- **The grid keeps its history only while its node is patched.** If an edit
  moves the grid to another place in the tree without a key, it is mounted
  again, empty. The emulator then writes its screen in `onResize`, which a
  new grid reports **[R]**; the scrollback in the core is gone. Give a
  terminal's view a `key`. (An op to write history into a new grid is not in
  wave 6; it is noted for D7's list, not promised.)
- **After a reload a kept grid reports its size once more** to the new
  `onResize`, so that the new code can draw without waiting for the user.
- **Timers of a kept resource** (a reconnect, say) belong to no version
  when `keep`'s factory starts them, or later the pinned library itself, with
  no code of the app on the stack: no reload stops them. The slot's `dispose`
  does.

For a restart Appliance needs the process outside the app's worker. That is
its design to make; decision 11 says what Aluminium would add then.

### 3.7 Whose is what the app asks for

A promise, a kept object or a menu that is still open can call the package
long after the version that set it up was replaced, and one that is starting
can reach for what the running one has. So whatever reaches the live app or
the session has an owner. It is found in this order:

1. **the handle** the call was given or is a method of: a `WindowHandle`, a
   component's handle, a dialog, a timer. It belongs to the version whose code
   got it; one made in `keep`, or by a pinned module, belongs to none;
2. **the code on the stack**: a frame of a version that is over wins, wherever
   it is; then one of a version that is starting; then the innermost frame of a
   reloadable module;
3. **who bound the function**: in dev mode `bind` of the package's functions, of
   the methods of its handles and of the timer functions remembers whose code
   called it (`c.onMessage = showToast.bind(null, 'New')`), for a bound function
   has no frame;
4. **the session**, when none of these says anything and a pinned module or an
   npm package is on the stack: it asks for itself. That is done, whatever
   version runs, unless a version that is starting had set it going;
5. **the code the package is calling**, when nothing of the above is known:
   handlers of events are the running version's, a timer's callback is that of
   who started it, a clean-up that of who registered it, and a promise's that of
   who gave it to `then`. For a version that is starting this counts always;
6. **nobody.**

| Owner | What happens |
|---|---|
| the version that runs | it is done |
| one that is starting | it waits for the commit; if the version fails, it never happens |
| one that was replaced or dropped | left out; told once for each version |
| nobody, while another version is on its way or was there | left out; told once for each function |
| nobody, in the first version; the session; or a kept handle, used by no reloadable code that can be told | it is done |

Where the handle and the code are of two versions, the one counts that may do
less. The order alone would let a version that is starting act at once
through a handle of the running one, and then fail.

**The bare function says nothing.** `c.onMessage = showToast`, called later by
the pinned object `c`, looks as if `c` had called it for itself, so it is done,
also when the version that gave it is over or never started. So does a function
bound in another way (`Function.prototype.bind.call(showToast, …)`). `bind` with
its clean-up avoids it (§3.6). A bare function given to a promise by a version
that is starting (`.then(clearTimeout)`) is known: it waits for the commit.

**A clean-up has the rights of its version to its own things**, though that is
over by then: `dispose` stops the timers that the factory of its slot started,
and a clean-up those that a pinned module started, which belong to nobody that
can be told. Not those of the running version, nor of another slot.

**What code that is over makes, does nothing**: its effects never run, its
computed values follow nothing, and its scopes are disposed from the start.

**Bun needs a setting for this.** JavaScriptCore leaves a function that ends in
a call out of the stack, and `() => showToast('New')` is one. So `alu-bun dev`
starts the app's process with `BUN_JSC_useTailCalls=0` (a value that the
environment has already counts for more); `alu-bun run` does not. An embedder
that calls `devMode()` in a process without it still has dev mode. It knows less
exactly whose code asks: after a reload it may leave out what a pinned module
asks for, or do what replaced code, or code that failed to load, does through a
kept object. dev.js looks at a stack of its own to know, says so once on the
console, and `status` has it in `notes`.

A test reads this table (`every function has its owner in the design`, in
dev-suite.mjs): a function of index.js, shell.js or reactive.js without a row
fails, and so does a row that reaches something and is not tried by a call
without a frame (test/dev/owners).

| Function | Reaches | Owner by | When it is nobody's |
|---|---|---|---|
| `WindowHandle.setTitle()`, `WindowHandle.setAppearance()`, `WindowHandle.focus()` | the window | the handle, the code | left out |
| `showAlert()`, `shell.openFileDialog`, `shell.saveFileDialog`, `shell.showDialog`, `shell.showToast`, `shell.announce`, `openFileDialog()`, `saveFileDialog()`, `showDialog()`, `showToast()`, `announce()` | the window; the first four wait for an answer, which is none for what is left out | the option `window`, the code | left out |
| `DialogHandle.close()` | the dialog | the handle, the code | left out |
| `Handle.focus()`, `Handle.write()`, `CellGridHandle.update()`, `CellGridHandle.requestFrame()` | the component: `Handle.write()` is every method that `ui.<Kind>.handle()` has beside `focus`, such as `scrollTo` | the handle, the code | left out |
| `invokeCommand()`, `shell.invokeCommand` | the running version's command | the code | left out |
| `shell.path` | nothing | no owner needed, it only converts a path to text or an array of the host's path units | |
| `registerFont()` | the core's fonts | the code | left out |
| `keep()` | the session's slots. One that a starting version makes is its own until the commit; if the running version makes the same key meanwhile, that one stays, and the starting version is loaded again, once; the second time, or in the third load, it fails | the code | gives what there is; makes nothing |
| `onReload()` | the session's clean-ups | the code | left out |
| `setTimeout()`, `setInterval()`, `setImmediate()` | the session's timers | the code | done: a pinned module's own, which goes on |
| `clearTimeout()`, `clearInterval()`, `clearImmediate()` | a timer. A version that is starting stops its own at once, any other at the commit | the timer, the code | done: a pinned module's own |
| `run()` | the declared windows | the code: that of a version whose modules are being evaluated | it throws, as in any app that has started |
| `signal`, `computed`, `effect`, `createScope`, `Signal.get()`, `Signal.peek()`, `Signal.set()`, `Signal.update()` | nothing by themselves; a write to a signal that a pinned module or `keep` has reaches the running version, and is not taken back (§4) | values of the version that made them, and end with it; a kept one is every version's | |
| `RowStore` | nothing by itself; a write to one that a pinned module or `keep` has: as for a signal (§4) | as for a signal | |
| `batch`, `untrack`, `onCleanup`, `cellStyle`, `cellWidth`, `capabilities`, `designKit`, `createHandle` | nothing | | |
| `useWindow`, `useWindowSize`, `useBreakpoint`, `useAppearance` | nothing | only while a window's UI is built; `useWindow` gives a handle of the version that builds | |
| `ui`, `component`, `Column`, `Row`, `Surface`, `Text`, `Button`, `TextInput`, `SecureInput`, `TextArea`, `Checkbox`, `Slider`, `Image`, `ProgressBar`, `Select`, `Shape`, `Switch`, `RadioGroup`, `NumberInput`, `Divider`, `Scroll`, `Spacer`, `FixedSpacer`, `Dyn`, `Show`, `List`, `ThemeScope` | nothing | views, which show something once a window has them | |
| `reactive.signal`, `reactive.computed`, `reactive.effect`, `reactive.createScope`, `reactive.batch`, `reactive.untrack`, `reactive.onCleanup`, `reactive.probe`, `reactive.__countOperations`, `reactive.__watchRuns`, `reactive.__recover`, `reactive.__owned`, `reactive.__detached`, `reactive.__liveScopes` | nothing | the runtime itself: values | |
| `shell.register`, `shell.callbackOf`, `shell.retire`, `shell.clear`, `shell.replaceCallbacks`, `shell.held`, `shell.shortcut`, `shell.lowerCommands`, `shell.declareCommands`, `shell.settle`, `shell.configureMenu`, `shell.dropMenu`, `shell.ofAnother`, `shell.menuOf`, `shell.callbacksWhere`, `shell.gave`, `shell.outdated`, `shell.lowerToolbar`, `shell.declareToolbar`, `shell.ask`, `shell.endRequests`, `shell.dropRequests`, `shell.settleRequests`, `shell.refusedRequest`, `shell.requestsIn`, `shell.refusedRequests`, `shell.targetWindow`, `shell.shellEvent` | nothing | the package's own: called while it mounts a version's windows, or by the functions above | |
| `__internals`, `__coverage` | nothing | the package's own, and its tests' | |
| `__renderer` | nothing by itself | the seam of the React package (`packages/aluminium-react`): what it makes goes through the same functions as the app's. Reloading an app with React is not designed yet | |

## 4. Failure

The rule: **a version that does not start never replaces one that runs.**
One exception: **what a version writes by itself into something that outlives
it is not taken back; write it in `bind`.** That is a field of an object that
`keep` holds, and likewise a signal, a row store or any variable of a pinned
module. The package cannot tell such a write from the pinned module's own. A
field with a function that changed on a kept object is named in the result, as
`keptChanged` (§3.6); the other writes are not seen.

| Failure | Found in step | What happens | Where it shows |
|---|---|---|---|
| Syntax error | 2, before any line runs | `failed`; old version runs on **[P]** | result, terminal, window notice |
| Import not found | 2 | `failed`; the error lists the paths tried, and a watcher watches them | the same |
| Throw at top level | 2 | `failed`; the half-evaluated generation is dropped, its `onReload` clean-ups run **[P]** | the same |
| No `run()` | 2 | `failed` (`noWindows`) **[P]** | the same |
| Half-written or empty file | 2 as a syntax error or `noWindows` **[P]**; mostly never seen, because a change set is whole (§7) | `failed` | the same |
| Throw in a root | 3 | `failed`; nothing was touched **[P]** | the same |
| Error in a prop closure, a `Dyn` builder, an effect, during or after the commit | 4 or later | `applied`, with `runtimeErrors`; the new version stays, as today's rule for a running app **[R]**. With `strict` in the request: the engine applies the previous version again at once and answers `failed` (`revertedAfterErrors`); if that one does not start again, or reports errors as it draws, `needsRestart` (`restoreFailed`) with both errors, and the state is `broken` | result, terminal, window notice |
| The first version never settles, or is in an endless loop | the start | the same deadline: the host gives it up (Node and Bun end the worker), `failed` (`timeout`); a repaired file starts it, in the same process | terminal, events |
| Late code of a version that was replaced or never started | any | each effect on a window goes through one gate (`acts` in dev.js), which asks whose it is (§3.7): what a starting version asks for is done at the commit, and that of a version that is over is left out, and logged once | the console |
| Endless loop at top level or in a root, QuickJS | 2 or 3 | an interrupt handler with a deadline (`loadTimeoutMs`, default 5,000) ends it: `failed` (`timeout`), old version runs on **[A]** | the same |
| Endless loop in a handler, QuickJS | later | in dev mode every turn has the deadline (`turnTimeoutMs`, default 10,000): the handler is ended and reported, the app goes on **[A]**. Outside dev mode there is no handler, as today | terminal, events |
| Endless loop, Node or Bun | any | the worker is stuck, the window still draws **[R]**. The controller, which is not in the worker, sees no answer within the deadline: `needsRestart` (`unresponsive`). It cannot be ended in place: the main thread is blocked in the native loop | result, terminal |
| The worker exits | any | as today the app ends **[R]**; the session reports `stopped` (`workerExited`) | result, terminal |

**Recovery.** After `failed` the session is as before: the same version, the
same digest. The next change set that starts replaces it. `revert` (§6.3)
goes to the version before, to the last one that had no errors, or to the
original.

**Where the error is shown**, each with an override in `DevOptions`:

1. **As data**, always: the result, and an `error` event for later ones.
2. **In the terminal**, by the client (`alu dev`): `file:line:col`, the
   message and three lines of source. `--json` prints the data instead.
3. **In the window**, by the package: a toast with the first error's place and
   message (an existing op, `ShowToast`; it never takes the focus) and
   " — error" after the title while the session is in error. Whether a toast
   can be made to stay until the next good load is not checked **[A]**;
   if it cannot, the title mark is what stays. `errorDisplay: 'window' |
   'none' | ((errors) => void)`. An overlay with the code frame is a later
   polish; a dialog is ruled out, because it would take the focus from the
   editor's user at every typo.

**An error as data:**

```ts
interface DevError {
  kind: 'syntax' | 'resolve' | 'load' | 'noWindows' | 'root' | 'runtime' | 'timeout' | 'engine';
  message: string;
  /** In the original source; absent only when the runtime gave no stack. */
  at?: { path: string; line: number; column: number };
  /** The mapped stack, innermost first. */
  stack?: { function?: string; path: string; line: number; column: number }[];
  /** What was running: 'effect', 'Dyn builder', 'onInvoke handler', ... */
  context?: string;
  version: number;
}
```

On QuickJS positions come from the source maps that exist **[R]**. On Node
and Bun type stripping keeps lines and columns **[A]** (Node replaces types
with blanks; Bun's stacks are mapped by Bun).

## 5. State

### 5.1 The default

**A signal keeps its value over a reload while the line that creates it is
unchanged.**

In dev mode `signal()` notes where it was called (a stack capture, §6.5).
Its key is the chain of the app's lines that led there, innermost first: the
creating line, then each caller's line, up to the module or the root, each as
`path|trimmed text`. So a component used on two lines makes two keys, and
they stay apart when the lines change places. At step 3 a new signal whose
key had a value in the old generation starts with that value.

**A key that occurs more than once is never guessed** (the coordinator's
ruling in D1's review; the first draft counted the occurrences, which is a
guess by order). If the same chain made several signals, in the old version
or in the new one (a loop, a `map`, two identical lines, a chain cut off by
the stack limit), all of them start fresh, listed once per key as
`state.reset: [{ at, reason: 'ambiguous', count }]` with the advice to give
them `reload: { key }`.

That a key occurs twice may be known only when the second signal is made,
and the first has had the old value by then; code may have read it. There is
no such provisional value (the second review's ruling): the load is dropped
as one that failed, clean-ups and all, and the same version is loaded once
more, with those keys known from the start. That second load is paid only in
this case, and inside the same time limit; each of the two runs its roots
once. If the second one, now that other values differ, repeats a further key,
there is a third, and in that one every signal starts fresh, listed as
`ambiguous` too: none has an old value, so none can turn out to have a wrong
one. Three loads at most.

```ts
const count = signal(0);      // shows 7: stays 7 after an edit anywhere else
const count = signal(10);     // you edited this line: starts at 10
const total = signal(0);      // renamed: a new key, starts at 0
```

Proved with a prototype on the counter **[P]**: the value survived an edit of
another line and a line added above; it started anew when the initial value
was edited, and again when that edit was taken back.

Why the line's text and not its number, or the order of creation: a line
number moves with every edit above it; an order shifts when a signal is added
in front, and then gives a value to the wrong signal without a word. Text
fails safe: any doubt is a new key and a fresh value. The price of the
chain is that an edit of a caller's line starts the signals under it afresh;
that is the same safe side.

Limits of the default:

- **Only plain data is carried**: primitives, plain objects and arrays of
  them, `Date`, `Map` and `Set` of them, up to 10,000 values deep-checked. An
  instance of a class would bring old code along, so a signal that holds one
  starts fresh. The result lists it: `state.reset: [{ at, reason:
  'notPlainData' }]`.
- **Only signals made while the app starts** (module evaluation and the
  roots). One made later in a handler, or in a `Dyn`, `Show` or `List`
  builder, is not carried; such a signal dies at every rebuild today **[R]**.
- **The shape has to fit.** If the old value and the new initial value are
  both objects and differ as array against object or in their keys, or are
  primitives of different types (neither `null`), the signal starts fresh,
  listed with `reason: 'shape'`. This is a shallow check; it catches a
  changed default object, not every change of a type.
- A creating expression of several lines is known by its first line.
- `computed` and effects are never carried: they are code.

An input bound to a signal (`text: name`) shows the signal. If the signal is
carried, the typed text is too; if it starts fresh, so does the field. An
input that is not bound keeps what the widget holds.

### 5.2 The typed overrides

```ts
signal(initial, {
  reload?: 'auto'      // the default above
         | 'reset'     // always start fresh
         | {
             key: string;                 // an own name, one per app: survives
                                          //   renames and moves. Two live signals
                                          //   with one key are both 'ambiguous'
             version?: number;            // raise it when the shape changes
             migrate?: (old: unknown, oldVersion: number) => T;  // else: fresh
           };
});

// There is no 'keep' by place among a file's signals: that is a guess by
// order. A component repeated over data keys its signals with the data:
// `reload: { key: `draft/${id}` }`. A scope that gives everything made in it
// a key prefix is noted for D2, to be built only if 'ambiguous' proves
// common in Appliance's code.

/** A value that is made once and survives reloads by identity. In an app
 *  that is not in dev mode: `create()`, once. */
function keep<T>(key: string, create: () => T, options?: {
  dispose?: (value: T) => void;
  /** Connect the kept value to this version's code: runs when this version
   *  goes live (the commit; the app's start), never for a version that
   *  fails to start. The function it returns runs before the next
   *  version's `bind`, and before `dispose`. */
  bind?: (value: T) => void | (() => void);
}): T;

/** Run `cleanup` before the next version starts, or when this one is
 *  dropped because it failed to start. Not at exit. */
function onReload(cleanup: () => void): void;
```

`keep` and `onReload` are in `'aluminium'`, so that an app needs no check for
dev mode. Outside dev mode `keep` is one `Map` lookup and `onReload` does
nothing.

A `keep` slot that the new version does not ask for is disposed at the
commit (its `dispose` runs). `DevOptions.state: 'auto' | 'reset'` sets the
default for the whole session.

### 5.3 Where signals are made

| Made | Over a reload |
|---|---|
| At module level, reloadable module | carried by the rule |
| In the `run` root | carried by the rule (the root runs once per generation) |
| In a `Dyn`, `Show`, `List` builder | not carried; they die at each rebuild already |
| In a handler | not carried |
| At module level, pinned module | untouched: the module is not evaluated again |

## 6. The control interface

### 6.1 Shape

One **session** per app. It lives in Rust (`aluminium-capi`, module `dev`,
Cargo feature `dev`), next to the core, off the app's thread: it must answer
"unresponsive" when the app's JavaScript is stuck.

The session speaks **one protocol: JSON messages**, requests with an `id`,
one result each, and events. Every way in carries those same messages:

| Way in | For | Rights |
|---|---|---|
| Rust: `DevSession::client(rights) -> DevClient` | an embedder; `alu dev` | what the embedder asks for |
| C ABI: `alu_dev_request`, `alu_dev_set_event_callback` | Bun, any language | the same |
| TypeScript, host side: `devMode(options)` from `@able.online/aluminium-node/dev` or `@able.online/aluminium-bun/dev`, on any thread by the app's handle | **Appliance's host process** | the same |
| TypeScript, in the app: `devSession()` from `'aluminium/dev'` | an app that changes itself | `inApp`, default none |
| A transport the driver brings: `session.attach(transport, rights)` | Appliance's relay to a VM | per attachment |
| The built-in local transport: `session.listen(options)` | another process: a launcher, an agent's tool, `alu dev` as a client | per token |

Nothing exists only in the CLI: `alu dev` is a `DevClient` plus a watcher and
a printer.

The dev protocol has its own version (`devProtocol: 1`), apart from
`PROTOCOL_VERSION`: it is JSON, read by name, and grows by adding fields and
methods.

### 6.2 The change set

```ts
interface ChangeSet {
  /** The driver's own id; comes back in the result. */
  id: string;
  /** The digest of the version this was made from. A session at another
   *  version answers `failed` (`staleBase`) and changes nothing. */
  base: string;
  /** Path (relative to the root, `/` separators) to the new source text, or
   *  `null` to remove the file. Erasable TypeScript or JavaScript. */
  files: Record<string, string | null>;
  /** Go back at once if the new version reports an error while it draws. */
  strict?: boolean;
}
```

A change set is applied whole or not at all. A version's digest is the
SHA-256, in hex, of its files in path order, each as `path NUL sha256(text)
LF`; a driver can compute it, or read it from `status`.

**From files** is a helper of the client library, not of the engine:
`ChangeSet::from_files(root, paths, base)` in Rust and `changeSetFromFiles`
in TypeScript read the files and build the set. This is the whole difference
between `alu dev` and Appliance: one reads the disk, the other is handed
text.

Ready-made modules (JavaScript with a source map) are left for later, as
Appliance said; the `files` field takes them when `maps` is added beside it.

### 6.3 Methods

| Method | Right | Does | Result |
|---|---|---|---|
| `hello` | any | first message of a transport | `{ devProtocol, rights, app, host: 'quickjs' \| 'node' \| 'bun', headless }` |
| `status` | read | | `{ state, version, digest, lastGood, modules: [{ path, digest, pinned }], windows, errors, indicator, notes }` |
| `apply` | replace | §3.4 with a change set | a `Result` |
| `revert` | replace | applies again `'previous'`, `'lastGood'`, `'original'` or a version number, as a new version | a `Result` |
| `versions` | read | | the last 20 (`DevOptions.history`): `{ version, digest, id, outcome, at }` |
| `sources` | read | the text of a version's files | `{ files }` |
| `errors` | read | | every error since the last `applied`, as `DevError` |
| `tree` | read | §6.5 | the tree |
| `capture` | read | §6.6 | a PNG, base64, with its scale |
| `act` | input | one driver command (§6.6) | the command's result |
| `settle` | read | waits until the app has answered every event and the core has drained | `{ settled, runtimeErrors }` |
| `subscribe` | read | which events to get: `result`, `error`, `log`, `status` | |
| `restart` | replace | asks the embedder to restart the app (§6.4) | `{ accepted }` |
| `stop` | replace | ends the app | |

`state` is `starting`, `running`, `error` (running the last good version,
with an error to show), `broken` (needs a restart), `unresponsive` or
`stopped`.

```ts
interface Result {
  id: string;                       // the change set's
  outcome: 'applied' | 'needsRestart' | 'failed';
  reason?: 'staleBase' | 'outsideRoot' | 'pinned' | 'commitFailed' | 'unresponsive'
         | 'revertedAfterErrors' | 'restoreFailed' | 'timeout' | 'load' | 'root' | 'noWindows' | 'rights';
  version: number;                  // the version that runs now
  digest: string;
  errors: DevError[];               // why it failed
  runtimeErrors: DevError[];        // applied, but reported these while drawing
  kept:   { nodes: number; signals: number; slots: string[] };
  lost:   { remounted: string[]; signals: { at: string; reason: string }[];
            requests: number; timers: number; dialogs: number };
  ignored: string[];                // "window 1: width"
  warnings: string[];               // advice, in words, once each
  keptChanged: string[];            // fields of kept objects set during the load
  ms: { load: number; build: number; commit: number; applied?: number; presented?: number };
}
```

**Undo** is `revert('previous')`. Versions are kept in memory, in the
session; the engine never writes a file. Going back is a load like any other,
so it keeps what a reload keeps. **The original** is version 0, and an app
started without dev mode always runs the files as they are.

Events: `result` (every one, for watchers that did not ask), `error` (a
runtime error, as `DevError`), `log` (a `console` line: level and text),
`status`.

### 6.4 Rust, C and TypeScript

Rust (`aluminium_capi::dev`, re-exported by `aluminium_js::dev`):

```rust
pub struct DevOptions {
    pub rights: Rights,                 // READ | REPLACE | INPUT: what any client may get
    pub in_app: Rights,                 // what the app's own code gets; default none
    pub root: Option<PathBuf>,          // default: the entry's directory
    pub pinned: Vec<String>,            // globs under the root
    pub state: StateDefault,            // Auto | Reset
    pub error_display: ErrorDisplay,    // Window | None
    pub indicator: Indicator,           // Title | OwnedByApp
    pub load_timeout: Duration,         // 5 s
    pub turn_timeout: Option<Duration>, // 10 s
    pub history: usize,                 // 20
    pub on_restart: Option<Box<dyn Fn(RestartReason) + Send>>,
}

impl DevSession {
    pub fn new(options: DevOptions) -> DevSession;       // the only way to turn it on
    pub fn client(&self, rights: Rights) -> DevClient;   // in process, any thread
    pub fn attach(&self, transport: impl DevTransport, rights: Rights);
    pub fn listen(&self, options: ListenOptions) -> io::Result<Endpoint>;
}
impl DevClient {
    pub fn request(&self, method: &str, params: serde_json::Value) -> Result<serde_json::Value, DevRefusal>;
    pub fn apply(&self, change: &ChangeSet) -> DevResult;   // and the other typed methods
    pub fn events(&self) -> Receiver<DevEvent>;
}
pub trait DevTransport: Send + 'static {
    fn send(&mut self, message: &str) -> io::Result<()>;     // one JSON message
    fn receive(&mut self) -> io::Result<Option<String>>;     // blocks; None: closed
}

// aluminium-js
pub fn load_app_dev(entry: &Path, session: &DevSession) -> Result<ScriptApp, AluError>;
```

A byte stream (`Read + Write`) is a `DevTransport` by `LineTransport`: one
message per line.

C ABI (in `aluminium.h` under `#ifdef ALUMINIUM_DEV`; the symbols exist only
with the feature):

```c
/* A session and a client are numbers, not pointers: 0 is none, and one that
   was freed is refused, on every thread. */
uint32_t alu_dev_new(const char *options_json);                 /* 0: see alu_last_error */
AluStatus alu_dev_bind(uint32_t dev, AluApp *app, const char *link_json, char **out_json); /* before alu_app_run */
char    *alu_dev_ask(uint32_t dev, const char *json);           /* the script host's questions */
AluStatus alu_dev_reply(uint32_t dev, const char *json);        /* and its answers */
AluStatus alu_dev_stopped(uint32_t dev);
void     alu_dev_free(uint32_t dev);
uint32_t alu_dev_client_new(uint32_t dev, uint32_t rights);
AluStatus alu_dev_client_send(uint32_t client, const char *json);          /* any thread */
char    *alu_dev_client_receive(uint32_t client, uint32_t wait_ms);        /* answers and events */
void     alu_dev_client_free(uint32_t client);
```

TypeScript, host side (`@able.online/aluminium-node/dev`, `@able.online/aluminium-bun/dev`; a module
of its own, so a package that leaves the file out has no dev mode):

```ts
import { run } from '@able.online/aluminium-node';
import { devMode } from '@able.online/aluminium-node/dev';

const dev = devMode({ rights: ['read', 'replace'], pinned: ['src/terminal/**'] });
const client = dev.client();                 // or dev.attach(transport, rights)
client.on('result', (r) => show(r));
await client.apply({ id: 'c1', base: (await client.status()).digest, files: { 'app.ts': text } });
process.exitCode = await run('app.ts', { dev });   // blocks this thread in the native loop
```

`run` blocks the thread it is called on **[R]**. A client therefore answers
from another thread: `dev.handle` is a number, and `devClient(handle)` in any
worker, or in the app's own worker, gives a client with the rights the
session allows. Requests go straight into the native library and results
come back by a thread-safe callback (Node) or a message (Bun), the two ways
event batches travel today **[R]**. Nothing here is Bun-only; Appliance's
Node 24 is the first target.

TypeScript, in the app (`'aluminium/dev'`, a module of the package that
`index.js` never imports):

```ts
import { devSession } from '@able.online/aluminium/dev';
const dev = devSession();      // null unless the embedder gave `inApp` rights
```

**Restart.** The session does not restart anything itself. `restart`, and
every `needsRestart`, call the embedder's `on_restart`. `alu dev` then runs
the app's clean-ups, and starts itself again with the same arguments (the
windows come back at their `autosave` frames); a session without the callback
only reports. Appliance decides for its own process.

### 6.5 The tree, and what a source position costs

`tree` gives the app's nodes, not the backend's widgets:

```ts
interface DevNode {
  id: number;                 // the node's id: the same while the node is patched, over reloads too
  testId?: string;            // the name that also survives a remount
  kind: string;               // 'ui.Button', 'Text', 'Dyn', ...
  key?: string;
  at?: { path: string; line: number; column: number };   // where the view was created
  text?: string;              // left out for a private node (§9)
  state?: { enabled, hidden, checked, value, selected, focused };
  frame?: [x, y, width, height];     // in its window, points
  window: number;
  widgets: number[];          // the backend's widgets it became
  children: DevNode[];
}
```

Two halves are joined by node id. The **core** knows frames, state and which
widgets a node became; the headless `dump` gains the node id of each widget
(JSON, not wire). The **package** knows kind, key, `testId` and the position.

**Ids for Appliance's comment tool.** `id` is exact for as long as the node
lives. A comment that must outlive a restart is tied to `testId` where there
is one, and else to the position with kind and text, which is what the agent
needs to find the code anyway.

**The cost of the position**, which needs a call site for each node:

- It is taken where the view is made (`ui.Button(...)`, `Text(...)`), by
  `new Error()` with a short `Error.stackTraceLimit` (6; the probe used 4), only in dev mode, and only
  when the session has the read right.
- The error object is stored, not read. Resolving it (finding the first frame
  outside the package, and on QuickJS mapping it through the source map)
  happens when `tree` is asked for.
- Measured, per view made **[P]**:

  | Host | Capture | Capture and read |
  |---|---|---|
  | Node 26 | 0.9 µs | 2.2 µs |
  | Bun 1.3 | 0.2 µs | 0.7 µs |
  | QuickJS, debug build of `alu` | 4.3 µs | 4.5 µs |

  The gallery makes 251 views: 0.05 to 1.1 ms on a first frame of 7 ms
  (Node) **[P]**. A list of 10,000 keyed views pays 2 to 43 ms once, in dev
  mode. Rows of a `ui.List` or `ui.Table` are data, not views **[R]**, and
  pay nothing.
- Memory: one error object per live view. Not measured **[A]**; if it
  matters the package resolves and drops them in idle time.
- Outside dev mode: one test of a module variable per view, the same as for
  `signal()` (§10).

No transform at build time is needed, and none would work on Node and Bun,
which strip the types themselves.

The same capture gives §5 its keys and D3 its matching: on a reload,
children are matched by creating line before position, so that a widget
added in the middle does not remount what follows.

### 6.6 Acting and capturing

`act` takes the commands of `aluminium_capi::driver` (click, type, key,
select, menu, row, cells, ...) **[R]**, with one addition: a widget may be
named by node id or `testId` as well as by label.

- **Headless** (`alu dev --headless`, and a session a test opens): complete
  from D3, because the driver exists **[R]**. `open(entry)` of the Node and
  Bun packages becomes a dev session on the headless backend with all three
  rights, so there is one driver path, not two.
- **A running native app** (D4 to D6): each backend gives the session its
  test driver in a form that does not own the loop. A request is posted to
  the UI thread (`UiHandle::run_on_ui`) and calls `snapshot`, `perform`,
  `send_key`, `capture` there; the loop that is already running does the
  pumping. This is a new entry in the backend contract ("a driver for a
  running app"), not a wire change. What each backend can do is declared, and
  a command it lacks is refused by name, as the driver's defaults do today
  **[R]**. Not tested **[A]**: the three drivers were written to own their
  windows, and how much of each assumes that is D4's first finding.

`capture` returns a window's content as the backend renders it
(`BackendTestDriver::capture` **[R]**). It is the app's own window only,
never the screen. The headless backend has no pixels and refuses.

### 6.7 Transports

**Aluminium ships one transport and takes any other.**

- **Brought by the driver** (`attach`): anything that carries JSON messages
  both ways. Appliance's relay to a VM, a `MessagePort`, a pipe it opened
  itself. This is the main road for Appliance, and Aluminium knows nothing of
  what is behind it.
- **Built in** (`listen`), off unless called: a Unix domain socket, or a
  named pipe on Windows, for the current user only (§9), one JSON message per
  line. `alu dev --control` uses it, and `alu dev status`, `alu dev apply`,
  `alu dev tree` are its clients, which is how an agent in a terminal drives a
  running app.
- **No TCP**, in any option.

### 6.8 What Appliance needs, and where it is

| Need | Answer |
|---|---|
| Drive from the host process, on Node 24 | `devMode()` and a client on another thread (§6.4) |
| Drive from another process, or over its own relay | `attach` with its transport; or `listen` (§6.7) |
| Files as text, atomic, with a base digest | `ChangeSet` (§6.2) |
| No watcher in the engine | there is none; `alu dev` has one (§7) |
| Terminals with process and scrollback | §3.6 |
| Windows, web views, unsent text, focus, scroll | §3.5 |
| The open project or page | a signal (§5), or `keep` |
| Running agents | `keep`, made by pinned code |
| A hook to clean up old code | `onReload` |
| "Say so and restart cleanly, never half-updated" | `needsRestart`; `commitFailed` stops patching (§3.4) |
| Applied, needs restart, failed, with the id | `Result` |
| Errors with file, line, original position | `DevError` |
| Last working version stays and can be gone back to | §4, `revert('lastGood')` |
| Tree with stable ids and source positions | §6.5 |
| Screenshots of its own window; clicking and typing as its own right | §6.6, §9 |
| Off in shipped apps; opt in from the app's code | §9 |
| A local socket for the user, a one-time token | §9 |
| Secret fields left out | §9 |
| Something visible while on | the indicator (§9) |
| A way to start the original | version 0; `run` without `dev` |
| First phase: atomic replace, clean-up hook, kept terminals and windows, structured errors, back to the last working version | all in D1 (§14) |

Not answered here, as Appliance said it does not know yet: several windows on
different versions (one session has one version), native parts (§12), web
apps.

## 7. File watching

**The engine does not watch.** Its input is a change set. So a driver with
its own watcher has nothing to turn off, and Appliance, which gets edits from
an agent, never has one.

**`alu dev` watches**, as a client:

- **Which files:** the `modules` of `status` that are not pinned: the module
  graph of the version that runs. Plus, after a `failed` with `resolve`
  errors, the paths that were tried, so that creating the missing file is
  seen. A file that no module imports is not watched.
- **How:** it polls size and modification time every 100 ms
  (`--poll <ms>`). A graph is tens of files; this costs nothing that can be
  measured, needs no dependency, and is blind to how an editor saves: a
  rename over the file, a delete and a create, a write in place all end as
  "the path has other content". A watcher on file events (`notify`) would
  save 50 ms on average and bring a dependency with platform code for
  each system; it can replace the poller later behind the same option.
- **Debounce:** after a change it waits until nothing changed for 30 ms
  (`--debounce <ms>`), so that a "save all" becomes one change set.
- **Half-written files:** it reads a changed file, and takes it only if a
  second look at size and time agrees. A file that is missing is waited for
  up to 500 ms before it counts as removed (editors that delete and create).
  What still slips through is a `failed` that the next poll corrects.
- **Off:** `alu dev --no-watch` starts the session and no watcher; with
  `--control` a driver then sends change sets.

## 8. Agents, and an app that changes itself

An agent's loop, with the methods of §6.3:

```text
status                      -> digest D0, version 3
apply { base: D0, files }   -> applied, version 4          (or failed: read errors, edit, apply again)
settle                      -> runtimeErrors: []
tree                        -> find the button by text or testId, see its `at`
act { cmd: 'click', id }    -> null
settle; tree; capture       -> check what changed
revert 'previous'           -> applied, version 5 (= 3)
```

- The base digest makes two writers safe: the second gets `staleBase` and
  reads again.
- `strict` is the agent's default: a version that draws with errors is gone
  before the next request.
- `settle` is what makes the loop deterministic; it is `open()`'s `settle`
  **[R]** behind the protocol.
- On the headless backend the whole loop runs without a window, which is how
  agents' tests and CI use it.

**An app that changes itself** uses the same road: `devSession()` from
`'aluminium/dev'` is a client like any other, with the rights the embedder
gave it under `inApp`. The apply runs after the handler that asked for it has
returned (a commit never runs inside the old generation's own call), and the
promise it returned resolves in the new generation's time with the result, or
is dropped with the old generation; the app reads the outcome from `status`
when it starts again. A shipped app of Appliance that lets its user change it
is this case: the host opts in with `rights: replace` and `inApp: replace`
for a change the user approved.

## 9. Security

**Off means absent.** Dev mode is on only when the program called
`DevSession::new` (Rust), `alu_dev_new` and `alu_dev_bind` (C) or passed
`{ dev }` to `run` (TypeScript). The libraries read no environment variable,
no argument and no file to decide it, and a test holds them to that (§13):
the dev modules may not name `std::env`, `process.env` or `argv` at all.

- `alu run` never creates a session. `alu dev` is another command, typed by a
  person. An app shipped as "the `alu` binary plus a script" can have it
  removed: `alu` built without the `dev` feature has no `dev` command.
- `@able.online/aluminium-node` and `@able.online/aluminium-bun` export `run` and `open` as today;
  `devMode` is in a module of its own.
- The prebuilt libraries contain the feature, or a shipped Appliance could
  not opt in. With no session there is no thread, no socket, no hook (§10).

**Three rights**, each a bit, on every client: **read** (status, errors,
logs, sources, tree, capture), **replace** (apply, revert, restart, stop),
**input** (act). A session has a ceiling (`rights`); a client, an attachment
and a token each get a subset. A method outside a client's rights is refused
with `rights`, and the refusal is logged.

**Who may connect.**

- In process: who holds the session or the handle.
- A transport the driver attached: the driver vouches for it, with the rights
  it gave.
- The built-in transport: a socket in a directory of mode 0700 under
  `$XDG_RUNTIME_DIR` or the user's temporary directory, itself 0600; on
  Windows a named pipe whose ACL names the current user only, with remote
  clients refused. The peer's user id is checked too where the system tells
  it (`SO_PEERCRED`, `getpeereid`) **[A]**.
- And a **token**: 32 random bytes, made per `listen`, valid for the first
  connection that shows it, then gone (`ListenOptions.tokens` for more, each
  with its rights). It is returned to the caller of `listen` and never
  printed, never put in an argument and never logged; `alu dev --control`
  writes it to a file of mode 0600 beside the socket, which the `alu dev`
  client commands read. A wrong token closes the connection; five close the
  listener.
- No network listener exists in the code.

**What capture and typing expose.** Read shows what is on the app's windows
and in its tree: assume it shows everything the user sees. Input can do what
the user can do in the app, including a "Delete" button. So:

- **Private nodes.** A `SecureInput` is always private. Any view can be
  marked (`private: true`; D7). A private node has no `text` in the
  tree, and `capture` paints its frame over, in the picture, before it
  returns. No right shows it: there are three rights, and none of them is
  "see what is private".
- Capture is the app's windows only. There is no screen capture and no
  capture of another app.
- Input goes to the app's widgets only, by id; there is no "type into
  whatever has the focus on this computer".
- File dialogs: `act` may answer one only with a path under the session's
  root, unless the embedder allows more.

**Reloaded code has the rights of the code it replaces**: the same process,
the same context, the same Node permissions. A change set may touch only
reloadable files under the root; it cannot add a pinned module or replace the
`aluminium` package. Under QuickJS that code has no I/O at all **[R]**.

**Visible while on.** The session marks every window: " — dev" after its
title (`Indicator::Title`). An app that shows its own mark says
`Indicator::OwnedByApp`; there is no "none". `status` reports which.

**The original.** Version 0 is never changed by the engine, which writes no
file. Starting the app without the dev call runs the files on disk.

## 10. Production cost

The claim: **an app that does not open a session pays nothing**, and it is
measured, not argued.

| What | How it is kept at zero | The test |
|---|---|---|
| Binary without the feature | the code is behind `#[cfg(feature = "dev")]` | `nm` on `libaluminium_capi` and `alu` shows no `alu_dev_` and no `dev::` symbol; `.github/scripts/without-dev.sh`, part of the gate, builds and tests without it and looks for both. The size is not that of before D1 to the byte, as the hooks in `index.js`, `shell.js` and `reactive.js` and four commands of the headless driver are in it: `alu` and `libaluminium_capi` are both 16 KB larger |
| Binary with the feature, no session | no thread, no socket, no interrupt handler, no timer wrap | a test starts the counter under `alu run`, counts threads and open descriptors, and compares with a build without the feature; size grows by less than 1 MB for `alu` and 550 KB for `libaluminium_capi`. Measured in D1 (release, stripped, macOS arm64): 918 KB and 498 KB. **React in `alu` has limits of its own** (feature `react`, 2027-01): 250 KB in a build without dev mode, measured 209–226 KB (the file grows in steps of 16 KB), which are React's production build with its reconciler (140 KB) and the files of `@able.online/aluminium-react` (76 KB); and 320 KB more with dev mode, measured 291–307 KB, which are React's development build (282 KB, minified) and Fast Refresh: that cannot work with the production build, and the production build is what `alu run` is to have. So dev mode may add 1.32 MB to `alu` in all, measured 1.24 MB, and 0.95 MB of that is its own, close to the 1 MB. **The 200 KB first written here was not met**: that was a guess at `sha2` and little else, and `sha2` is 8 KB of it. The rest is the session (versions, results, and their JSON), the watcher, printer and options of `alu dev`, and 40 KB of `dev.js`. If size ever matters, the next step is a crate of its own for the session, built for size |
| The package | `dev.js` is not imported by `index.js`; `index.js` holds one module variable, `dev`, which is `null` | on QuickJS the engine counts the built-in modules it evaluated: `aluminium/dev.js` is not among them. On Node `process.moduleLoadList`-style tracing of the worker's imports shows the same |
| Hot paths | the only added work is `if (dev !== null)` in `signal()`, in a view's constructor, in `run()`, and at the commit of a flush | `test/bench/table.mjs` and `flood.ts` stay within their noise (±2 %, ten runs, thread CPU time as in W6-P); a new microbench makes a million signals with and without the test |
| Behaviour | nothing changes without a session | the first-frame dumps of every example are the same bytes as before D1 (`example-sessions.mjs` already compares them **[R]**) |
| `keep`, `onReload` | a `Map` lookup; nothing | unit tests; they are in the dumps' apps |

## 11. Type checking

**Never on the reload's road.** Types are erased today **[R]**, and a check
of the gallery by `tsc` takes seconds; a reload takes milliseconds.

**Beside it**, in `alu dev`, from D8:

- If the project has a `tsconfig.json` and a `tsc` (in `node_modules/.bin`,
  or on the path), `alu dev` starts `tsc --noEmit --watch --pretty false`
  with it and reads its output. `alu` bundles no compiler.
- Each diagnostic becomes a `DevError`-shaped record with `kind: 'type'` in
  the terminal, under the reload's own line, and in a `diagnostics` event.
  It never blocks a reload, and it is not an error of the session: a version
  with type errors that runs, runs.
- Default: on when both are found, else off with one line that says how to
  get it. `--check off | tsc | <command>`.
- A driver does its own checking before it applies; Appliance already does
  ("checked and shown as a diff, and only then applied"). `diagnostics` is
  the client's event, not the engine's.

## 12. Rust apps

Out of scope to build; the interface leaves room. Nothing in §6 names
JavaScript except the text in a change set. Sessions, versions, results,
errors, the tree, `act`, `capture`, rights and transports are the core's and
the backends'. A Rust app would open a session the same way and get `tree`
(with positions from `#[track_caller]`, which costs less than a stack),
`act` and `capture` from D3 to D6 for nothing. `apply` would answer
`needsRestart` for every change at first, with the embedder's `on_restart`
doing `cargo build` and the restart; a later design could load a rebuilt
library and patch the tree through the same five steps, since the Rust
reconciler patches as the JavaScript one does. The tray and status items,
which only Rust can make today, are app-level objects in the core and would
stay over such a reload as windows do. No field of the protocol would have to
change, which is the test of "room".

## 13. Targets and tests

### 13.1 Targets

For `examples/gallery.ts` (1,359 lines, 251 nodes), release builds, on the
Mac that runs the suites; the PC and the GTK container get their own
baselines in D1 and may be 2× these.

| From, to | Target p50 | p95 | Measured today |
|---|---|---|---|
| `apply` received → ops handed to the core (QuickJS) | 15 ms | 30 ms | not built |
| The same, Node and Bun | 15 ms | 30 ms | 9 ms on Node, prototype **[P]** |
| Ops handed → core drained | 10 ms | 20 ms | not measured **[A]** |
| Core drained → frame presented, native | 16 ms | 33 ms | not measured **[A]** |
| **`apply` → picture** | **40 ms** | **80 ms** | |
| Save → `apply` (the watcher: 100 ms poll, 30 ms quiet) | 80 ms | 135 ms | by construction |
| **Save → picture, `alu dev`** | **120 ms** | **215 ms** | |
| A change that fails: `apply` → result | 20 ms | 50 ms | not timed; the failing probes sent nothing **[P]** |
| counter, `apply` → picture | 20 ms | 40 ms | 0.7 ms of JavaScript **[P]** |
| A restart (`needsRestart`), to first frame | 400 ms | 800 ms | 190 ms for a debug `alu`, headless **[P]** |
| 200 reloads of the gallery: memory | **not met**: 110 MB on QuickJS, 125 MB on Node, 143 MB on Bun (20 MB was the target; withdrawn, see below) | | measured in D1 |

**The memory target cannot be met on these engines.** Measured in D1: a heap
snapshot on Node before and after 20 reloads shows no node, view or
subscription of an old version, only its module: the text, the compiled code
and what its top-level variables hold. None of the three engines can unload a
module. It is 0.5 to 0.7 MB for a save of a file as long as the gallery, and
goes with the process. The target of 20 MB is withdrawn.

**How they are measured.** Every `Result` carries `ms`: `load`, `build`,
`commit` from the package's clock; `applied` when the core has drained the
batch; `presented` when the backend has shown the next frame (the drivers'
`presented` and `frame_times` of wave 6 **[R]**). `alu dev --bench <n>`
changes one text of the app `n` times through the same road as a save,
including the watcher, and prints p50 and p95 of each span; on the headless
backend the spans end at `applied`. The numbers go in the phase's PR, per
host and platform.

### 13.2 Tests

**The package, with a recording host, on Node and Bun** (no core; fast; the
prototype's harness):

- Reload of every example: no `CreateNode`, no `RemoveNode`, and the batch is
  the same on Node and Bun.
- Each row of §4's table that is marked for steps 2 and 3: the batch list is
  empty and `held()` is unchanged after the failure; the next good load
  applies.
- State: the cases of §5.1 and each override; plain-data and shape refusals
  are listed in the result.
- `keep` identity; `onReload` order; a slot that is no longer asked for is
  disposed; a dropped generation runs its own clean-ups.
- Timers, requests, dialogs, callbacks of the old generation: none left
  (`held()` is that of a fresh start plus the kept slots).
- 200 reloads: `held()` does not grow.

**The headless backend, on all three hosts** (the real core; the driver):

- A session opens the gallery, types in an unbound field, focuses a control,
  scrolls a list, selects a table row, then applies a change elsewhere: the
  widget ids of the dump are the same, and text, focus, scroll and selection
  are too. This is the test that turns §3.5's **[A]** marks into facts.
- A cell grid with history: after a reload `cells` shows the same screen and
  history, and the new `onInput` gets what is typed.
- A web view keeps its widget; no navigation is recorded.
- A menu open during a reload: an item chosen after it runs nothing.
- An alert open during a reload: the old promise resolved `null`; answering
  the alert reports nothing.
- The same session script gives the same results and dumps on QuickJS, Node
  and Bun (`scripted-sessions.mjs` is the model **[R]**).
- An endless loop: QuickJS answers `timeout` and runs on; Node and Bun answer
  `unresponsive` within the deadline.
- `staleBase`, `outsideRoot`, `pinned`, `strict`, `revert` to each target.

**Security** (headless, every platform's CI job):

- With every `ALUMINIUM_*` variable set, and `--dev`, `--inspect` and the
  like as arguments, `alu run` has no session: no thread, no socket.
- A source check: the dev modules name no environment or argument API.
- Each method with each subset of rights: refused exactly where §6.3 says.
- The socket's mode and directory; a second user cannot connect (Linux
  container, two users); a wrong token; a token used twice; the token is in
  no output of `alu dev --control`.
- `tree` and `capture` leave a `SecureInput` out.

**Native, one job per platform** (local: the Mac, the GTK container, the PC;
no CI is to be started for this):

- The headless session above, on the native backend, compared field by field
  with the headless run, by the conformance runner's method **[R]**.
- Focus: before and after 20 reloads the key window and the first responder
  are the same, and the app was never activated (the editor keeps the
  keyboard). On macOS this is the test that matters most to a person.
- Typed text with an IME composition in progress survives a reload.
- No flicker: `presented` shows no frame without content between the last
  old and the first new one.
- `--bench 50` meets §13.1.
- From D4: `act` and `capture` on a running app, against the same script on
  the headless backend; a capture has the private frames painted over.

## 14. Phases

Each is one agent and one review. The wire stays at 20 until D7. The dev
protocol is JSON under its own version and is not "the wire".

### D1. Reload in place, on all three hosts, and `alu dev`

**Gives:** `alu dev app.ts`, `alu-node dev app.ts`, `alu-bun dev app.ts`:
save, and the window shows it; a broken save changes nothing and prints the
error. And the in-process interface for a driver: `apply`, `revert`,
`status`, `errors`, results and error events.

**Does:** generations and the five steps (§3); the default state rule, `keep`
and `onReload` (§5); the session in Rust with versions, digests, results and
errors as data, in-process clients only (§6.1 to 6.4, without `attach`,
`listen`, `tree`, `act`, `capture`); the three hosts' loading (§3.3); the
QuickJS interrupt handler; the watcher and the printer of `alu dev`; the
terminal error display and the title marks.

**Files:** `packages/aluminium-ts/dev.js`, `dev.d.ts` (new); `index.js`,
`shell.js`, `cells.js`, `index.d.ts` (hooks, `keep`, `onReload`);
`host/worker.js`, `host/runner.js`, `host/runner.d.ts`;
`packages/aluminium-node/{dev.js,worker-native.js,main-native.js}`,
`packages/aluminium-bun/{dev.js,ffi.js,worker-native.js,main-native.js}`;
`crates/aluminium-capi/src/dev/**` (new), `lib.rs`, `include/aluminium.h`,
`Cargo.toml` (feature `dev`, `sha2`); `crates/aluminium-node/src/lib.rs`;
`crates/aluminium-js/src/engine.rs`, `dev.rs` (new);
`crates/alu/src/{main.rs,dev.rs,watch.rs}`; `docs/TYPESCRIPT.md`,
`docs/BINDINGS.md`. No backend crate, no core crate.

**Wire:** none. C ABI: additive.

**Accepts:**

- The package and headless lists of §13.2, except what names `tree`, `act`
  on a running app, `capture` or a transport.
- Appliance's first-phase list, each as a headless test: a change set of two
  files is applied whole or not at all; `onReload` ran before the new code;
  a cell grid kept its history and a `keep` slot its object; a window kept
  its id and frame; every failure of §4 gives a `DevError` with path, line
  and column in the original; `revert('lastGood')` and `revert('previous')`.
- §10's table, whole.
- Natively on the Mac, by hand and by the focus test: 20 reloads of the
  gallery, the editor keeps the keyboard. GTK and the PC: the same when a
  machine is free; D1 does not wait for the PC.
- `--bench 50` numbers for each host in the PR.

D1 is the largest phase. If the review says it is two, the cut is: D1a the
package, the session and QuickJS; D1b Node and Bun. The brief asks for all
three in the first, so the cut is the fallback, not the plan.

### D2. The protocol to other processes, rights, the mark

**Does:** `attach` and the built-in local transport with tokens (§6.7, §9);
rights on every client; `'aluminium/dev'` for an app that changes itself
(§8); `alu dev --control`, `--no-watch`, and the client commands `status`,
`apply`, `revert`, `errors`, `stop` (the state overrides,
`reload:` and `DevOptions.state`, are in D1 already); the notice in the window; `Indicator`.

**Files:** `crates/aluminium-capi/src/dev/{transport,rights,listen}.rs`;
`packages/aluminium-ts/dev.js`, `dev.d.ts`, `reactive.d.ts`;
`packages/aluminium-{node,bun}/dev.js`; `crates/alu/src/dev.rs`;
`docs/DEV_MODE_GUIDE.md` (new, for users). **Wire:** none.

**Accepts:** the security list of §13.2; a second process applies and
reverts over the socket on macOS, Linux and Windows; a stream brought by a
test stands in for Appliance's relay; an app applies a change to itself and
the result is the next generation's.

### D3. The tree, positions, and the headless driver behind the session

**Does:** call sites for views (§6.5); `tree`, `settle`, `log` events; `act`
on the headless backend, by id, `testId` or label; `open()` on top of a
session; matching by creating line on a reload; `sources`, `versions`.

**Files:** `packages/aluminium-ts/{dev.js,index.js}`, `host/runner.js`;
`crates/aluminium-capi/src/{driver.rs,dev/inspect.rs}`;
`crates/aluminium-core/src/headless.rs` (the node id of a widget, read
only). **Wire:** none.

**Accepts:** the tree of every example names a path, line and column that
holds the call that made each node; the costs of §6.5 are measured again in
release builds; a widget added in the middle of a stack remounts nothing;
the existing `open()` suites pass unchanged on the new road; §8's loop runs
as a test on all three hosts.

### D4, D5, D6. A running native app: AppKit, GTK, Win32

One phase and one agent per backend crate, in that order.

**Does:** the backend's driver for an app that runs its own loop (§6.6);
`act`, `capture` and frames in `tree` from the native widgets; `presented`
in results. D4 also writes the contract's text and the trait changes.

**Files:** D4: `crates/aluminium-core/src/inspect.rs`,
`docs/BACKEND_CONTRACT.md` ("A driver for a running app"),
`crates/aluminium-macos/src/appkit/driver*.rs`,
`crates/aluminium-capi/src/dev/native.rs`. D5: `crates/aluminium-gtk/src/linux/driver.rs`.
D6: `crates/aluminium-windows/src/win32/driver.rs`. **Wire:** none.

**Accepts:** the native list of §13.2 for that platform; a capture of the
gallery equals the golden of the same scene within the suite's tolerance; a
command the backend lacks is refused by name.

### D7. Wire 21, one step

**Does**, appended, in one PR with golden bytes: `Op::SetWindowRoot { window,
root }`; `Op::CancelRequest { id }` for an alert or file dialog, answered by
the request's usual event with `null`; `Prop::Private(bool)` and its client
prop on composites. The core and the headless backend carry them; a native
backend declares the two new capabilities off until its own small follow-up
(three follow-ups, no wire change). The package then swaps roots in place,
ends the old generation's alerts, and takes `private: true`.

**Files:** `crates/aluminium-core/src/tree/**`, `protocol/**`, `headless/**`;
`crates/aluminium-capi/src/schema.rs`; the generated `schema.js`, `wire.d.ts`;
`packages/aluminium-ts/{index.js,shell.js,dev.js}`; both contracts' text.

**Accepts:** a version 20 message is refused; the bytes are pinned; a root of
another kind keeps its window on the headless backend; an alert of an old
generation is gone after a reload; a private node is out of the tree and
painted over in a capture.

### D8. Type checking beside the reload, and polish

**Does:** §11; the error overlay with a code frame in the window, if the
toast is not enough; `alu dev --bench` as a documented command; `notify`
behind the watcher's option only if the owner wants it.

**Files:** `crates/alu/src/{check.rs,dev.rs}`; `packages/aluminium-ts/dev.js`.
**Wire:** none.

### Order

D1 → D2 → D3 can each start when the one before is merged. D4 needs D3; D5
and D6 need D4's trait and can run together. D7 is independent after D1 and
goes when no other wire change is in flight. D8 is last and can be dropped.

Appliance can start on D1's in-process interface, and gets its transport in
D2, its tree in D3 and its screenshots on macOS in D4.

## 15. Open questions

1. Does sending a list's or table's `items` again on a patch reset its
   selection or scroll? (§3.5; D1's first headless test.)
2. Can a toast stay until it is replaced? (§4.)
3. Does `module.registerHooks` behave on Node 24 as on 26? (§3.3; D1 runs
   the Node suite on 24.)
4. How much of each native test driver assumes that it owns the windows?
   (§6.6; D4.)

Settled in D1: timers of a kept resource are its `dispose`'s to stop (§3.6),
and memory per reload is what the engines keep of a module (§13's table, 0.5
to 0.7 MB for a file as long as the gallery).

## Appendix A. The probes

Nothing was built and no window was opened. The scripts are in the thread's
storage (`thr_3g2jske42b/dev1-probes/`), not in the repository. Machine: the
Mac of the suites, Node 26.14.0, Bun 1.3.14, and a debug `alu` of this commit
built by another worktree.

| Probe | What it did | Result |
|---|---|---|
| `probe1.mjs` with `index.js.probe.diff` | A copy of the package with steps 2 to 4 of §3.4 added (60 lines). A host that records batches. Loads an example, reloads it four times through a resolve hook that puts a generation in the URL | counter: 7 nodes, 13 ops, 0 created or removed. gallery: 251 nodes, 615 ops, 54 KB, 0 created or removed; 5.6 ms load, 0.1 ms build, 3.2 ms commit. First load of the gallery: 32 ms import, 7 ms start, 1,204 ops |
| the same, with broken versions | a syntax error, a throw at top level, a throw in the root, no `run()`, an empty file, then a good one | each failed with no op sent and `held()` unchanged; the good one applied |
| `probe2.mjs` | the state rule of §5.1 as 20 lines: key = the creating line's text | −3 after three clicks stayed −3 over an edit elsewhere and over a line added above; `signal(10)` gave 10; back to `signal(0)` gave 0 |
| `mem.mjs` | two modules whose text is only in memory, loaded three times as three generations | Node: `registerHooks` `resolve` + `load` with `module-typescript` works. Bun: `onLoad` + `delete require.cache[path]` works |
| `bun-q.mjs`, `bun-v.mjs` | other ways on Bun | a query in the URL does not reload, not even the entry; a plugin namespace for a dynamic import does not resolve; deleting from `require.cache` does reload, also what the entry imports |
| `stack.js` | 20,000 `new Error()` at depth 12, with and without reading `.stack`, limit 4 | §6.5's table |
| `swap.ts` under `alu run --headless --dump` | a root that imports a second module after the first frame and gives it to a `Dyn` | QuickJS loads a new module into the running context and the real core accepts the patched tree (exit 0, the dump shows the second version). It does not show kept widgets: the swap landed before the headless window was mounted |
| `time alu run gallery.ts --headless` | three runs, debug build | 0.17 to 0.20 s |

Not probed, and why: anything against a mounted window (needs a build, and
the disk fell to 11 GB during the work), the QuickJS versioned loader and
interrupt handler (the same), every native claim (no windows on this
machine), Node 24.
