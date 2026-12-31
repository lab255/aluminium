# aluminium-ts

TypeScript API for [Aluminium](../../README.md) apps.

| File | What it is |
|---|---|
| `ui.js`, `ui.d.ts`, `kit.d.ts` | Generated from the core: the design-system components (`import { ui } from '@able.online/aluminium'`), their props, and the options of `designKit`. Do not edit; regenerate as below. |
| `index.js` | The `aluminium` module: builders, the reconciler and the app runtime, emitting tree-op batches to a host. Embedded in the `alu` binary and served for `import ... from '@able.online/aluminium'`. |
| `index.d.ts` | Its types: one builder type per widget, so a method a widget ignores is a compile error. |
| `globals.d.ts` | Types for the runtime globals `alu run` adds: `console` and the timer functions. |
| `reactive.js`, `reactive.d.ts` | The JavaScript reactive runtime under `index.js` (signals with object identity, computed, effect, batch, untrack, scopes). |
| `schema.js`, `wire.d.ts` | Generated from the core by `aluminium-capi`: the tree-ops vocabulary (node kinds, props, events, defaults) and the wire types. Do not edit; regenerate with `ALUMINIUM_BLESS=1 cargo test -p aluminium-capi --test generated`. |
| `test/` | Type-level tests (`types.test.ts`) and the reactive runtime's unit tests. |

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

Run with `alu run app.ts` (native widgets) or `alu run app.ts --headless`
(build + validate without a display, for CI). For editor support, map the
module in `tsconfig.json` and include the globals:

```jsonc
"paths": { "@able.online/aluminium": ["packages/aluminium-ts/index.d.ts"] },
// ...
"include": ["*.ts", "packages/aluminium-ts/globals.d.ts"]
```

## Checks

```sh
npm ci
npm run typecheck   # tsc on ../../examples, test/types.test.ts and doc programs
npm test            # reactive runtime unit tests on Node
npm run test:bun    # ... and on Bun
```
