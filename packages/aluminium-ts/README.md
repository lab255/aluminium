# @able.online/aluminium

Apps with native windows and controls (AppKit, GTK 4, Win32) in TypeScript,
without a browser: the API of [Aluminium](https://github.com/lab255/aluminium).
This package has signals, components and the types. A host runs the app:
[`@able.online/aluminium-node`](https://www.npmjs.com/package/@able.online/aluminium-node) on Node.js,
[`@able.online/aluminium-bun`](https://www.npmjs.com/package/@able.online/aluminium-bun) on Bun, or the
`alu` command, which has this package built in.

> Not on npm yet. Until then use it from [the repository](https://github.com/lab255/aluminium).

```sh
npm install @able.online/aluminium @able.online/aluminium-node
```

```ts
import { run, signal, ui } from '@able.online/aluminium';

run({ title: 'Counter', width: 320, height: 220 }, () => {
  const count = signal(0);
  return ui.Page({},
    ui.Text({ text: () => `Count: ${count.get()}`, role: 'largeTitle' }),
    ui.Button({ label: '+1', onInvoke: () => count.update((c) => c + 1) }),
  );
});
```

```sh
npx --no-install alu-node run app.ts              # in a window
npx --no-install alu-node run app.ts --headless   # build and check it without one, for CI
```

## Types

The package brings its own. On Node and Bun, `@types/node` or `@types/bun` has
the types of `console` and the timers; name it in the tsconfig, as
`"types": ["node"]` or `"types": ["bun"]`. For an app that only `alu run` starts, the
package has them itself:

```jsonc
"types": [],
"include": ["*.ts", "node_modules/@able.online/aluminium/globals.d.ts"]
```

In the repository, `paths` finds the package:
`"@able.online/aluminium": ["packages/aluminium-ts/index.d.ts"]`.

## More

[TypeScript](https://github.com/lab255/aluminium/blob/main/docs/TYPESCRIPT.md) ·
[React](https://github.com/lab255/aluminium/blob/main/docs/REACT.md) ·
[Widgets](https://github.com/lab255/aluminium/blob/main/docs/WIDGETS.md) ·
[Layout and style](https://github.com/lab255/aluminium/blob/main/docs/LAYOUT_AND_STYLE.md) ·
[Theming](https://github.com/lab255/aluminium/blob/main/docs/THEMING.md)

MIT licence.

## In the repository

| File | What it is |
|---|---|
| `ui.js`, `ui.d.ts`, `kit.d.ts` | Generated from the core: the design-system components (`import { ui } from '@able.online/aluminium'`), their props, and the options of `designKit`. Do not edit; regenerate as below. |
| `index.js` | The `aluminium` module: builders, the reconciler and the app runtime, emitting tree-op batches to a host. Embedded in the `alu` binary and served for `import ... from '@able.online/aluminium'`. |
| `index.d.ts` | Its types: one builder type per widget, so a method a widget ignores is a compile error. |
| `globals.d.ts` | Types for the runtime globals `alu run` adds: `console` and the timer functions. |
| `reactive.js`, `reactive.d.ts` | The JavaScript reactive runtime under `index.js` (signals with object identity, computed, effect, batch, untrack, scopes). |
| `schema.js`, `wire.d.ts` | Generated from the core by `aluminium-capi`: the tree-ops vocabulary (node kinds, props, events, defaults) and the wire types. Do not edit; regenerate with `ALUMINIUM_BLESS=1 cargo test -p aluminium-capi --test generated`. |
| `test/` | Type-level tests (`types.test.ts`) and the reactive runtime's unit tests. |

### Checks

```sh
npm ci
npm run typecheck   # tsc on ../../examples, test/types.test.ts and doc programs
npm test            # reactive runtime unit tests on Node
npm run test:bun    # ... and on Bun
```
