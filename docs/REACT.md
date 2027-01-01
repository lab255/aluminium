# React

`@able.online/aluminium-react` lets you write an Aluminium app with React: function
components, hooks, context, Suspense, and the npm libraries built on them.
It is React itself (19.3), with a renderer that shows Aluminium's components
where `react-dom` shows HTML elements. There is no DOM and no CSS.

```tsx
import { useState } from 'react';
import { Button, Page, run, Text } from '@able.online/aluminium-react';

function Counter() {
  const [count, setCount] = useState(0);
  return (
    <Page>
      <Text role="largeTitle">{count}</Text>
      <Button label="Add" onInvoke={() => setCount((c) => c + 1)} />
    </Page>
  );
}

run({ title: 'Counter', width: 320, height: 220 }, <Counter />);
```

The [signals API](TYPESCRIPT.md) stays as it is, and needs less time and
memory. Take React if you know it, or want the libraries that come with it.
An app uses one of the two for its views.

## Getting started

Aluminium is a pre-release, and `@next` takes the newest one:

```sh
npm install @able.online/aluminium@next @able.online/aluminium-react@next @able.online/aluminium-node@next react@~19.3.0
npm install --save-dev oxc-transform@~0.165.1 typescript @types/react@~19.3.0
```

and have `package.json` start the app, with `"type": "module"`:

```json
"scripts": {
  "dev": "alu-node dev app.tsx",
  "start": "alu-node run app.tsx"
}
```

`npm run dev` opens it. A script finds only what the app has installed, which a
bare `npx alu-node` does not promise: outside of a script it is
`npx --no-install alu-node dev app.tsx`, and `bunx --no-install alu-bun dev app.tsx`.

On Bun take `@able.online/aluminium-bun@next` instead of `@able.online/aluminium-node@next`,
and `alu-bun` in the scripts.
[TYPESCRIPT.md](TYPESCRIPT.md#install) says which systems there are libraries for.

To work on it, or to try what is not released, use it from this repository:

```sh
npm ci --prefix packages/aluminium-react
cargo build -p aluminium-node -p aluminium-capi   # the core, for Node and Bun
```

An app may have any patch release of React 19.3. A renderer uses parts of React
that change between minor releases, so `react-reconciler` and `scheduler` are
pinned exactly, and another minor version of React needs a new version of this
package. With another React an app ends at the start, in an error that names both
versions and what to install.

A `.tsx` file runs as it is, on Bun and on Node:

```sh
cd packages/aluminium-react
bun ../aluminium-bun/bin/alu-bun.js run examples/counter.tsx
node ../aluminium-node/bin/alu-node.js run examples/counter.tsx
```

Node reads no JSX itself. An app that has `.tsx` or `.jsx` files needs a compiler
for them, which is not installed with this package:

```sh
npm install --save-dev oxc-transform@~0.165.1
```

`alu-node` finds it and compiles each file as it is loaded, with the automatic
JSX runtime of React; errors name the places in your file. It does not check
types. An app that is compiled to `.js` before does not need it. Neither does
one on Bun, except in [dev mode](#dev-mode).

The compiler options that matter, for the editor and for `tsc`:

```json
{
  "compilerOptions": {
    "target": "ES2022",
    "module": "NodeNext",
    "jsx": "react-jsx",
    "strict": true,
    "noEmit": true,
    "allowImportingTsExtensions": true
  }
}
```

**Import the app's own files by their whole name**, `./Row.tsx`. That is the one form
that Node, Bun, `alu` and `tsc` all take, with these options and `"type": "module"`.
`tsc` would also take `./Row.js`, as it expects to write that file; Node and `alu`
run the files as they are and say that `./Row.tsx` is there.

`--headless` builds the window and checks it without showing it, as
[elsewhere](TYPESCRIPT.md#headless-mode).

The examples are in `packages/aluminium-react/examples`, each the twin of one
in `examples/`: `counter.tsx`, `temperature.tsx` (a form) and
`showcase-notes.tsx` (a whole app: lists, an editor, commands, toolbar,
dialogs, alerts, toasts).

## With `alu`, without Node or Bun

`alu` has React in it, and `@able.online/aluminium-react` too. There is nothing to
install, and it compiles JSX itself:

```sh
alu run app.tsx
alu dev app.tsx     # with Fast Refresh, see "Dev mode"
```

`alu run` has React's production build, `alu dev` the development build. An app
that imports no React does not load any of it.

**The React in `alu` is always the one that runs.** `alu` reads no
`node_modules`, so an app that has a `react` there, for its editor or for Node,
gets one React and not two. It is the version that this package is tested with.

The engine is QuickJS and not that of Node or Bun. What is different for a React
app, as our tests for React have found it by running there too:

* **No packages.** Only `react`, `react/jsx-runtime`, `@able.online/aluminium-react`,
  `@able.online/aluminium` and files of your own can be imported. A library has to be a
  file: bundle it once, without React.

  ```sh
  echo "export * from 'zustand'" > zustand.src.js
  npx esbuild zustand.src.js --bundle --format=esm --outfile=lib/zustand.js \
    --external:react '--external:react/*' '--define:process.env.NODE_ENV="production"'
  ```

  Then `import { create } from './lib/zustand.js'`. Jotai and Zustand run so as they
  are. TanStack Query needs an `AbortController`, which the app has to define before.
  In dev mode pin the directory (`--pin 'lib/**'`): it is then loaded once, as a
  package is.
* **No APIs of Node or of browsers**: no `fetch`, `node:fs`, `AbortController`, `URL`,
  `TextEncoder`, `structuredClone`, `setImmediate` or `Intl`. There are `console`,
  `setTimeout`, `setInterval`, `queueMicrotask` and `performance.now()`, and what is of
  the language itself.
* **The app runs in the window's own thread**, and not in a worker. While a
  component renders or a handler works, the window does not answer, so what takes
  long is noticed sooner. `Atomics.wait` throws.
* **In dev mode a file cannot wait at its top level** for a timer or for something that
  React does later: such a version is refused. `await import('./x.js')` works.
* **What waits in `keep` for a `setTimeout`** of a version that was replaced never
  settles, and there is no `node:timers/promises` to wait with instead.
* **`react/compiler-runtime` is not there**, so code that React Compiler has
  compiled does not run.

A small app (`counter.tsx`) starts in 24 ms and takes 9.8 MB; its twin with signals
takes 18 ms and 7.7 MB. A click costs 0.28 ms with React and 0.05 ms with signals.
(Release build, headless, on an M-series Mac: read them against each other, as a
busy one takes twice as long.) `alu` is 0.5 MB larger for React. If that matters, build it
without: `--no-default-features --features dev`, or with neither.

## Windows

`run(options, element)` declares a window, at the top level of the entry file.
Call it once for each window the app starts with. The options are those of
[the signals API](TYPESCRIPT.md#the-aluminium-module): size, commands,
toolbar, theme. It gives the window's root: `root.render(<Other />)` shows
something else, and throws once the window is closed.

The options are outside of any component. What changes in them is a closure
over a signal, or a signal; a component reads the same signal with `useSignal`:

```tsx
import { Button, run, signal, useSignal } from '@able.online/aluminium-react';

const count = signal(0);
const add = () => count.update((c) => c + 1);

function Add() {
  return <Button label={`Add to ${useSignal(count)}`} onInvoke={add} />;
}

run({
  title: 'Counter',
  commands: {
    groups: [{ group: { title: 'Count' }, items: [{ id: 'count.add', title: 'Add', shortcut: 'primary+=', onInvoke: add }] }],
  },
}, <Add />);
```

So **`commands`, `toolbar` and `theme` take a signal, not React state**: no
component renders them. Where they depend on a component's state, let that write
a signal in an effect, and have the option read it:

```tsx
import { useEffect, useState } from 'react';
import { Page, run, showToast, signal, TextInput } from '@able.online/aluminium-react';

/** What the commands know of the note. */
const draft = signal('');

function Note() {
  const [text, setText] = useState('');
  useEffect(() => draft.set(text), [text]);
  return <Page><TextInput a11yLabel="Note" text={text} onInput={setText} /></Page>;
}

const send = () => showToast(`Sent: ${draft.peek()}`);
run({
  title: 'Note',
  commands: () => ({
    groups: [{ group: { title: 'Note' }, items: [{ id: 'note.send', title: 'Send', enabled: draft.get() !== '', onInvoke: send }] }],
  }),
}, <Note />);
```

If only the options and one component use it, keep it in the signal alone, as in
the first example.

One option is React's own. `updates` says when a state change that no handler
made (a timer, an answer from a server) is rendered:

* `'sync'`, the default: in the turn it is made in, as with signals;
* `'react'`: when React's scheduler has time, as in `react-dom`.

A change made in a handler is rendered before the next event in both, and
`startTransition` always gives way to the user. The choice is the app's: once
one window asks for `'react'`, it holds for all.

`<StrictMode>` works as in `react-dom`, which means that effects are set up
twice at first. Put it outermost, around the element that `run` gets.

## Components

Every component of [`ui`](TYPESCRIPT.md#components-ui) is here under its name,
with the same props. Import them; there are no string
elements such as `<button>`.

* **Children** are what a container shows: `<VStack>`, `<Page>`, `<Form>`. A
  string or number among them is a `Text`. In a `<Text>`, children are its
  text: `<Text>Count: {n}</Text>`. It has one style, so it takes strings and
  numbers only, not elements: put two `Text`s in an `HStack`.
* **Slots** of a component with several are props:
  `<StatusBar leading={<Text>Ready</Text>} />`. One that shows a single view
  refuses two; put them in a `VStack`. `<Suspense>` and `<Activity>` work there
  too: the one that is not hidden shows. (If several are not, one shows and the
  error is reported.) What is hidden keeps its state and
  values, but in such a slot its native controls are made anew when it comes
  back, so a caret, a scroll position and the undo history are lost. Put the
  `<Suspense>` in a `VStack` in the slot to keep those.
* **A prop takes a value, not a closure.** React renders again when something
  changes. A signal is taken for any prop but a slot, and then updates that prop
  without a render.
* **A wrong prop, child or slot throws while React renders**, before the window
  changes. An error boundary catches it; without one the window is left empty and
  the error is reported: with a prop that may be meant (`onClick` is `onInvoke`
  here), and, with React's development build, the place where the element is
  written.
* **A ref** gives the component's handle: `focus()`, and for some kinds more
  (`append` of a `LogView`, `reload` of a `WebView`, `scrollTo` of a `List` or a `Table`,
  `update` and `requestFrame` of a `CellGrid`). `autoFocus` gives the
  component the keyboard when it is first shown.
  Once the component is gone, a call on a handle that the app still has does
  nothing.

### Inputs

As in `react-dom`, an input is controlled or left alone.

```tsx
import { useState } from 'react';
import { Checkbox, Field, Form, Section, TextInput } from '@able.online/aluminium-react';

export function Profile() {
  const [name, setName] = useState('');
  return (
    <Form>
      <Section>
        {/* Controlled: it shows what the state says. */}
        <Field label="Name"><TextInput text={name} onInput={(t) => setName(t.toUpperCase())} /></Field>
        {/* Left alone: only its first value is given. */}
        <Field label="Notes"><TextInput defaultText="None" onInput={(t) => console.log(t)} /></Field>
        <Checkbox label="Remember me" defaultChecked />
      </Section>
    </Form>
  );
}
```

* With the value given (`text`, `checked`, `on`, `selected`, `value`, …) the
  control shows that value after every event. If the handler does not take what
  the user did, or there is none, the control goes back.
* With `default…` instead, it keeps what the user did. That is a first value: it
  counts when the component is made. To give one later, change it or take it
  away does nothing.
* When the value given is taken away, the control keeps what it shows, and from
  then on that is the user's.
* With a signal given, it writes into that signal.

The app runs beside the window, not in it, so the user can type while a handler
still runs. Nothing typed is lost by that: a text written in answer to an older
edit does not replace a newer one, and the handler then hears of the newer
one. While an input method composes, the answer waits for its end.

What the app sets later is its newest state, and is shown: where work that began
with an older edit ends after a newer one, compare or cancel it in the app
before you set its result.

### Keys and records

A key tells React which child is which, and so which native control stays, with
its focus and text. Two rules matter more here than in a browser.

**Give a component that shows one record that record's key.** This holds for
a component by itself too, not only for one in a list:

```tsx
<Editor key={note.id} note={note} />
```

Without the key, React uses the same component for the next record. Its
`useState` still holds the draft of the one before. And as the app hears of
events a little after they happen, **a late event of the old record can reach
the new one**: the user types into note A, the app switches to note B before it
hears of that, and B's handler is called with A's text. With the key, the old
component's late events find nothing and are dropped. Only the app knows which
record a component shows, so the key is the way to say it, here and in the
signals API.

After an `await`, act on the record that was asked about (`note.id` from
before it), not on what is selected by then.

**React compares keys as text**: `key={42}` and `key="42"` are the same. In the
signals API they are two. If records of two kinds share a list, put the kind in
the key: ``key={`folder-${id}`}``.

### Lists

`<List>` shows rows from data. A row is no component: `row` says what is shown
of an item, as text and an icon. That is why ten thousand rows are no trouble.

```tsx
import { useState } from 'react';
import { Button, List } from '@able.online/aluminium-react';

interface Song { id: number; title: string; artist: string; liked: boolean }

const songId = (song: Song) => song.id;

export function Songs({ songs, like }: { songs: readonly Song[]; like: (id: number) => void }) {
  const [current, setCurrent] = useState<number | null>(null);
  return (
    <List
      label="Songs"
      buildRows="visible"
      items={songs}
      rowKey={songId}
      row={(song) => ({ title: song.title, subtitle: song.artist })}
      accessory={(song) => <Button label={song.liked ? 'Unlike' : 'Like'} onInvoke={() => like(song.id)} />}
      selection={current}
      onSelect={setCurrent}
    />
  );
}
```

Its props are those of [the signals API](TYPESCRIPT.md#lists-and-tables), but
for these:

| Signals | React |
|---|---|
| `key` | `rowKey`, as `key` is React's own |
| `accessory` in what `row` returns | the prop `accessory`: `(item) => <Button … />` |
| `selection`, `multiSelection`: a signal | the value, or a signal; also `defaultSelection` and `defaultMultiSelection` |
| `handle` | `ref`, with `scrollTo(key)` |

* **Replace an item to change its row**, as with any state: the same object is
  not read again. Each new array is compared with the last, and only the rows that
  differ are sent. An edit of a `RowStore` (`new RowStore(songs)`) costs only
  what it changed, and does not render the component around the list.
* **Functions may be written in place.** `row` runs for every item when it is
  another function than before: a few milliseconds for 10,000 rows. For a list
  that long in a component that renders often, define it outside the component.
* **The selection is controlled or left alone**, as an input is. With
  `selection={current}` the list shows that, whatever the user does; `null` is no
  row. `selection={null}` with an `onSelect` is a list whose rows only open
  something.
* **A selected key may have no row** (yet, or any more). Nothing is shown for it,
  your state stays as it is, and the row is selected as soon as it is there: a
  saved selection may be given before the rows are loaded. When a selected row
  goes, `onSelect` is told once what is left, `null` or the other keys. If you
  do not take that, the row is selected again when it comes back. A first value
  waits for its row too, until the user selects something. A signal is written
  to, as in the signals API: there the key is gone. In a `<Table>` a `disabled`
  row cannot be selected, so its key waits in the same way until it is enabled.
* **A row can be empty.** If `row` or `accessory` throws for an item, the error
  is reported and that row shows nothing. With a `RowStore` it stays as it was.
* **A list of another record's rows needs a key** (`<List key={folder.id} … />`),
  for the reason [above](#keys-and-records).

**`accessory`** shows components at the trailing edge of a row. They have the
context and the error boundaries that are around the list.

A component in a row that waits for its data (`use(promise)`) leaves its cell
empty until the data is there. The other rows stay, and a `<Suspense>` around the
list does not show its fallback for it. To show something in the meantime, put a
`<Suspense fallback={…}>` inside `accessory`.

It is called for each item, and what it gives is rendered for the rows on screen
only. For a row without an accessory return `null`, `undefined` or `false`: such a
row keeps no place for one, so its `detail` is at the edge of the list. A
component that is there and renders nothing does keep the place, as it does in
the signals API: decide in `accessory`, not in the component.

**What a component in a row keeps with `useState` is lost when its row scrolls
away**, and its effects end: with `buildRows="visible"` only the rows on screen
and a few beyond have views. What has to stay belongs in the item, or in state
outside the list, by the row's key. When `<Suspense>` or `<Activity>` hides the
list, the rows that are on screen before and after keep it. In a `<Dialog>` they
do not: a dialog that is hidden closes, and its list starts at the top again.

The effects of a row that scrolls away end a moment *after* those of the rows that
come on screen have begun, once the core has said that it does not want the row
back. So for that moment both are there: what there is only one of, like a player,
should be handed over by its owner outside the list, not taken in one row's effect
and given back in another's. The effects of a row that leaves the data end at once,
before those of new rows begin. In a test with the headless driver that moment is a
timer: after a scroll, run `{ cmd: 'timers', ms: 1 }` to see the effects end.

```tsx
import { useState } from 'react';
import { List, Switch } from '@able.online/aluminium-react';

export function Files({ files }: { files: readonly { path: string }[] }) {
  // Not in a component in the row: it would be off again after scrolling.
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const pick = (path: string, on: boolean) =>
    setPicked((now) => new Set(on ? [...now, path] : [...now].filter((p) => p !== path)));
  return (
    <List
      buildRows="visible"
      items={files}
      rowKey={(file) => file.path}
      row={(file) => file.path}
      accessory={(file) => (
        <Switch a11yLabel="Include" on={picked.has(file.path)} onToggle={(on) => pick(file.path, on)} />
      )}
    />
  );
}
```

Sorting and editing keep the state of the rows on screen, and the native controls
in them with what is typed there. Both go when the row scrolls away, so give a
field in a row its `text`, not a `defaultText`.

`<Sidebar>` has no views in its rows: `items` are records, and `selected`,
`defaultSelected` and `onSelect` are as with other inputs. A key without a row
waits for it, as in a list; when a filter hides the selected row, `onSelect` is not told.

### Tables

`<Table>` shows rows from data under column headers. All that is said of lists
above holds for it too: the rows' keys, the selection, `RowStore`, and what a
component in a row keeps.

```tsx
import { useState } from 'react';
import { ProgressView, Table, type TableColumn, type TableSort } from '@able.online/aluminium-react';

interface Download { url: string; name: string; bytes: number; done: number }

const COLUMNS: readonly TableColumn<Download>[] = [
  { id: 'name', title: 'Name', cell: (d) => d.name, sortBy: (a, b) => a.name.localeCompare(b.name) },
  { id: 'size', title: 'Size', cell: (d) => ({ number: `${d.bytes} B` }), sortBy: (a, b) => a.bytes - b.bytes, width: 90 },
  { id: 'done', title: 'Done', view: (d) => d.done < 1 && <ProgressView value={d.done} /> },
];

export function Downloads({ downloads }: { downloads: readonly Download[] }) {
  const [sort, setSort] = useState<TableSort | null>({ column: 'name', direction: 'ascending' });
  return (
    <Table label="Downloads" items={downloads} rowKey={(d) => d.url} columns={COLUMNS} sort={sort} onSort={setSort} />
  );
}
```

| Signals | React |
|---|---|
| `view` in what `cell` returns | the column's `view`: `(item) => <ProgressView … />` |
| `sort`: a signal | the value, or a signal; also `defaultSort` |
| `layout`: a signal | the value, or a signal; also `defaultLayout` |

* **`cell` is data, `view` is components.** A cell shows the text, the icon and
  the view that it has. For a cell without a view return `null`, `undefined` or
  `false`; a column that has only views needs no `cell`. The text is also what a
  search by typing and a screen reader find, so give one where there is one.
* **The sort is controlled or left alone.** Without a word from the app, a click on
  the header of a column with a `sortBy` sorts by it. With `sort={sort}` the table
  shows that, whatever the user does: take what `onSort` says. `null` is the order
  of the items. A column without a `sortBy` is the app's to sort: its header
  tells `onSort`, and the table shows the arrow.
* **`layout`** is the columns' order and widths. To keep the user's, save what
  `onColumnsChange` says and give it back as `defaultLayout` at the next start.
  As with every first value, one that comes after the table is there counts for
  nothing: render the table when it is loaded, or say it as `layout`.
* **A column's `id` is its name.** Columns may come, go and change places: what is
  in the cells of one that stays keeps its state.
* **`columns` may be written in place**, as functions may. Defined outside the
  component they cost nothing when it renders.

### Cell grids

`<CellGrid>` is the screen of a terminal
([Cell grids](TYPESCRIPT.md#cell-grids) has its props and what a frame can
write). Its text is not in its props: a program writes it through the grid's
ref, so a frame costs no render.

```tsx
import { useRef } from 'react';
import { CellGrid, type CellGridHandle } from '@able.online/aluminium-react';

export function Terminal() {
  const grid = useRef<CellGridHandle>(null);
  const typed = useRef('');
  /** Write the program's whole screen. */
  const redraw = () =>
    grid.current?.update((frame) => {
      frame.clearAll().put(0, 0, '$ ').put(0, 2, typed.current);
      frame.cursor({ row: 0, column: 2 + typed.current.length });
    });
  return (
    <CellGrid
      ref={grid}
      label="Terminal"
      grow={1}
      autoFocus
      onResize={redraw}
      onClear={redraw}
      onInput={(input) => {
        if (input.type === 'text') typed.current += input.text;
        redraw();
      }}
    />
  );
}
```

* **Keep the program's screen in a ref or outside React,** not in state: nothing
  else shows it. Write from handlers, effects and the program's own events, not
  while React renders.
* **Write the whole screen in `onResize` and in `onClear`.** The first `onResize`
  comes when the grid has its place, also when it is shown again after it was gone.
  A grid of `columns` by `rows` has none at first: write its first frame in an effect. Under
  `<StrictMode>` in development an effect runs twice, so write the whole screen
  there too.
* **It takes keys while it has an `onInput`.** That may come and go: the grid keeps
  its text and its history. `mode` says otherwise.
* **What `<Activity>` hides keeps its text and its history.** React takes the ref
  back for that time, so `grid.current` is `null`: keep what is printed meanwhile,
  and write it when the ref is there again, in a layout effect.

### Boxes, scroll views and spacers

`<Surface>` is the themed one (a card, a group, a toolbar), and `<Box>` the bare
one that you draw yourself. A box stacks what is in it, and has no look but what
you give it:

```tsx
import { useState } from 'react';
import { Box, HStack, Scroll, Spacer, Text, VStack } from '@able.online/aluminium-react';

export function Tag({ name, onRemove }: { name: string; onRemove: () => void }) {
  const [over, setOver] = useState(false);
  return (
    <Box
      a11yRole="button" a11yLabel={`Remove ${name}`} cursor="pointingHand"
      padding={[10, 4]} cornerRadius={12} background={over ? { system: 'accent' } : '#88888833'}
      onHover={setOver} onInvoke={onRemove}
      onKeyDown={({ key }) => key === 'Backspace' && onRemove()}
    >
      <Text>{name}</Text>
    </Box>
  );
}

export function Tags({ names, remove }: { names: string[]; remove: (name: string) => void }) {
  return (
    <Scroll>
      <VStack>
        {names.map((name) => <HStack key={name}><Tag name={name} onRemove={() => remove(name)} /><Spacer /></HStack>)}
      </VStack>
    </Scroll>
  );
}
```

* **`<Box>`** is the builder `Surface()` of the signals API.
  * Its layout: `padding`, `gap`, `align` and `justify`, in points.
  * Its look: `background`, `borderColor` with `borderWidth`, `cornerRadius` (a
    number, or `{ topLeft, … }`), `shadow`, `opacity` and `material`.
  * What it tells of: `onInvoke` (a click, or Space), `onPointer` with
    `pointerEvents`, `onHover`, `onKeyDown` and `onFocus`. With `onInvoke` or
    `onKeyDown` it takes the keyboard, unless `focusable={false}`.
  * For assistive technology: `a11yRole`, and for a control with a value
    `a11yRange` and `onAdjust`. Give a box the role and the `onInvoke` that it
    needs from the start: on Linux what it is said to be cannot change later.
    When the role is taken away again, the box and what is in it are made anew.
* **`<Scroll>`** shows one view and scrolls it up and down. It takes the space
  there is, unless it has a `height` or `grow={false}`. `scrollBars` is `'auto'`,
  `'overlay'` or `'classic'`. Only Windows can draw both of the last two. On macOS
  and GNOME the user's system setting decides, whichever you give, and the log line
  "unhandled Prop `ScrollBars` ignored" is no fault. A whole window that scrolls is
  a `<Page>`.
* **`<Spacer>`** is the space that is left in a stack, or `size` points of it.

### Text areas, images and shapes

In the signals API these are builders, `TextArea()`, `Image()` and `Shape()`.
Here they are components, and what the builder has as methods are props:

```tsx
import { useState } from 'react';
import { Image, Shape, TextArea, VStack } from '@able.online/aluminium-react';

const TICK = { viewBox: [16, 16] as [number, number], d: 'M 2 8 L 6 12 L 14 4' };

export function Post() {
  const [text, setText] = useState('');
  return (
    <VStack>
      <Image src="cover.png" fit="cover" a11yLabel="Cover" height={160} />
      <TextArea grow a11yLabel="Text" text={text} onInput={setText} />
      {text !== '' && <Shape path={TICK} stroke={{ color: { system: 'accent' }, width: 2 }} />}
    </VStack>
  );
}
```

They take the size, margin, `grow`, `hidden`, `tooltip`, `testId` and the
accessibility props that other components do, and `cursor` and `contextMenu`.
To hear of the pointer over one of them, or to give an image the keyboard, put it
in a `<Box>`. A text area keeps the keys typed in it to itself.

* **`<TextArea>`** is an input as [above](#inputs): `text` and `onInput`, or
  `defaultText`. It also has `fontSize`, `fontFamily`, `figures`, `borderless`,
  `scrollBars`, `tabKey`, `enabled`, `controlSize` and `onFocus`. It has no
  placeholder.
* **`<Image>`** needs a `src` (a file's path) or a `symbol` (of the platform's
  own, so an SF Symbol on macOS). For a symbol that is on every platform use
  `<Icon>`. It has no size of its own: without a `width` and a `height` it is
  100 by 100.
* **`<Shape>`** draws the outline `path` with a `fill`, a `gradient` and a
  `stroke`. `onPointer` tells of presses and drags on it.

The props can change, but for `borderless` and `scrollBars` on Windows, where
the first value stays. When `fontSize`, `fontFamily` or `controlSize` is taken
away again, the control is made anew, as the core has no way to unset them. A text area that has only a `defaultText` then starts with
that. Give another value instead, or hold the text in the state.

### Themes

`<ThemeScope theme={…}>` gives what is directly in it, and all that holds, a
theme of its own. It adds no view. A string directly in it is themed too; the
bare string that a component of yours returns is not: return a `<Text>`.

### Dialogs and portals

A `<Dialog>` is open for as long as it is rendered:

```tsx
import { useState } from 'react';
import { Button, Dialog, showToast, TextInput, VStack } from '@able.online/aluminium-react';

export function NewFolder() {
  const [asking, setAsking] = useState(false);
  const [name, setName] = useState('');
  const close = (action: number | null) => {
    setAsking(false);
    if (action === 0) showToast(`Created ${name}`);
  };
  return (
    <VStack>
      <Button label="New Folder…" onInvoke={() => setAsking(true)} />
      {asking && (
        <Dialog
          title="New Folder"
          actions={[{ title: 'Create', role: 'default' }, { title: 'Cancel', role: 'cancel' }]}
          onClose={close}
        >
          <TextInput autoFocus a11yLabel="Name" text={name} onInput={setName} />
        </Dialog>
      )}
    </VStack>
  );
}
```

`onClose` gets the index of the button, or `null` where the user closed it
another way. The window's toolbar does nothing meanwhile, unless you say
`toolbar="active"`: then its buttons and menus work. The title, the buttons,
`dismissal` and `toolbar` are those it opens with.

`createPortal(children, handle)` shows children in another component, given
that component's handle, and `createPortal(children, { in: handle, slot: 'leading' })`
in one of its slots. Hooks and context come from where the portal is rendered.

`showAlert`, `showToast` and `announce` are functions, as in the
[signals API](TYPESCRIPT.md#alerts). Call them in handlers and effects, not
while rendering.

## Hooks

| Hook | Gives |
|---|---|
| `useSignal(signal)` | the value of a signal or `computed`, as it changes |
| `useWindow()` | the window: `setTitle`, `setAppearance`, `focus`, and what `showAlert` takes as `window` |
| `useWindowSize()` | `{ width, height }` of its content |
| `useBreakpoint()` | `'compact'`, `'medium'` or `'expanded'`; renders again only when that changes |
| `useAppearance()` | `'light'` or `'dark'` |

React's own come from `react`. `flushSync(f)` is this package's: it runs `f`
and renders what that changes before it returns.

## Dev mode

```sh
npm install --save-dev oxc-transform@~0.165.1   # on Node and on Bun
npm run dev                                     # the script above
```

`alu dev app.tsx` needs no compiler, as it has one.

Save a file, and the open windows show it. [Dev mode](TYPESCRIPT.md#dev-mode)
is that of the signals API, with the same options, results and errors, and React's
Fast Refresh in it: a component goes on with the new code and keeps its state.
Bun needs the compiler too, but only here: it marks the components and hooks in
each file. Without it dev mode stops at the first file of a React app and
says what to install. Start dev mode again once it is there.

**What stays:** the state and refs of a component (`useState`, `useReducer`,
`useRef`), the controls with their focus, typed text, selection and scroll
position, and an open `<Dialog>`. Signals keep their values by the rules of dev
mode.

**What begins anew:**

* **A component whose hooks changed**: another one, another order, or another
  name or initial value of a `useState`. The same goes for a change in a hook of yours that
  it calls. What is around it goes on, and the result names it under `remounted`.
* **A component that got another name or moved to another file.**
* **Class components, `lazy` ones, and a default export without a name**
  (`export default () => …`), with all that is in them. Give the function a
  name, and it goes on. The result does not name these.
* **What a module makes at its top level**: a Zustand store, a `QueryClient`, a
  Jotai store. All of the app's modules run again at each save. Make it in
  [`keep`](TYPESCRIPT.md#what-is-kept), and it stays:
  `const useNotes = keep('notes', () => create(…))`. A context needs nothing: it
  stays the same one while the line that makes it does.
* **Everything, under `NODE_ENV=production`**: that build of React has no Fast
  Refresh.

**All effects run again at each save**, whatever their dependencies: first the
clean-ups of the old code, then the effects of the new one. This is different
from Vite, which runs only the effects of the components in the files that
changed. Here every module runs again, and no old code goes on. A connection that
is opened in an effect is closed and opened at each save; if it is to live longer,
make it in `keep`. Two things to know of clean-ups:

* **They write to the signals of their own version**, whose values the new one has
  taken over by then. So a count that effects keep in a module's signal
  (one more when they start, one less in the clean-up) grows with each save. Keep it
  in a pinned module, or give the signal `{ reload: 'reset' }`.
* **What they begin ends with them**: an effect, a `showDialog` or `showAlert` (its
  promise gives `null`), a timer.

**A version that throws is not shown.** Before a save counts, React renders the
whole app with the new code once and throws the result away: no effect runs
and no control changes. Of each `<List>` and `<Table>` it tries the first 20
rows, with what `row`, `cell`, `accessory` and `view` give for them. If any of this
throws, the version before runs on with its state,
and the error is printed with its place in your file. An error in a row further down
is printed when that row is made, and does not hold the version back. This render starts
with new state. So an error that comes only with the state there is now
(`items[3].name`, with four items added by hand) is found when the window
is already on the new code: the window is empty then, unless an error boundary
shows something, and the error is printed. The next good save brings the window
back, but its state is lost. With `--strict` dev mode goes back to the version
before by itself, also with new state.

Two things to keep to, for this render:

* **Do not write to a store while rendering**, one in `keep` least of all: the
  store is the running version's too, which shows what a version wrote that was
  then refused. No more than that value comes through: the controls, the state
  and the effects of the running version stay its own.
* **What is in a row must not need what an effect sets**, such as
  `api.current.name(item)` in an `accessory`, with `api.current` set in a
  `useEffect`. In the window the rows come after the effects, here no effect has
  run: every save is refused, with "in a row of a `<List>` or `<Table>`, which
  dev mode tried before any effect ran". Pass the value itself, or read it as
  `api.current?.name(item)`.

**Timers end with the version whose code started them.**

* A promise in `keep`, such as a query of a kept `QueryClient`, never settles if
  it waits for a `setTimeout` of a version that was replaced or that failed. A
  `fetch` goes on. For a wait take the one that goes on as well:
  `import { setTimeout as sleep } from 'node:timers/promises'`.
* A timer that a component starts while it renders, and not in an effect, is
  started by the render that is thrown away too, so an interval can run twice.

**A `computed` that a handler makes** and puts in `useState` no longer follows
anything after a save. Make it in `useMemo` or in the initializer of `useState`.

## What of npm works

What needs only React works. The tests run Jotai, Zustand and TanStack Query
as they are on npm.

What needs `react-dom` or a browser does not: component libraries that render
HTML (MUI, Radix), CSS-in-JS, routers that use the address bar, drag-and-drop
and animation libraries that measure elements, form libraries that read inputs
through refs. Most form and router libraries have a part without DOM (controlled
fields, a memory router), and that part has what it needs here; we have not
tested any.

The app runs in a worker, with the APIs of Node or Bun: `fetch`, `fs`, timers.
There is no `window` and no `document`. `alu` has [less](#with-alu-without-node-or-bun).

## What comes later

* **Speed.** A change costs more time and memory than with signals. It has been
  measured, and will be worked on. One thing to avoid until then, in both APIs:
  many children that come or go one by one in a component that is shown. Each
  of them renders that component again in the core. Where records are loaded,
  put them in a container that comes with them:
  `{notes && <VStack>{notes.map(…)}</VStack>}`.

## How it works

React renders in the app's worker. At the end of a turn the renderer sends what
changed to the core as one batch of the ops that the signals API sends too
([BINDINGS.md](BINDINGS.md)). Each component's props are checked by the
`@able.online/aluminium` package while React renders, so a render that throws, or that React
drops, changes nothing on screen.

If the core refuses an op of a batch, only that op is missing. That is a fault
of ours or of the host, not of a component, so no error boundary sees it. The
package reports the error, and the renderer makes it good, once:

* Mostly the core can say which component the op was for. That one gets all its
  values and its place again, and keeps what the user typed, its caret and its
  scroll position. If it is not there it is made again, with all that is in it.
  A frame of a `CellGrid` that is lost is not written again: write the whole screen
  now and then if that matters. A grid that is made again is empty, and has its
  `onResize` called, one of `columns` by `rows` too.
* If nobody can say it, or a component that is gone is still there, all that is in
  that window or dialog is made anew from what React has. State, effects and refs
  stay. Carets, scroll positions and what the user did in controls that are left
  alone go. This is reported as an error of its own.

If that is refused as well, the error that is reported says so, for a component
with its name and the op's. The renderer tries again when that component, or
something in that window, next changes: a child that comes or goes counts. Until
then it may show something old.

If the op was a part of the record that a widget shows (the items of a `Select`,
say), the widget does nothing for the user until its whole record has arrived;
the package sends that again
([When an op is refused](BINDINGS.md#when-an-op-is-refused)).

In `packages/aluminium-react`, `ui.js` and `ui.d.ts` are generated from the
core's list of components (`cargo test -p aluminium-capi --test generated`).
`npm run typecheck`, `npm run test:node` and `npm run test:bun` run its tests;
they need the core built as above.
