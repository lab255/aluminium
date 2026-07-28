# aluminium-ts

TypeScript API for [Aluminium](../../README.md) apps. The runtime module
(`index.js`) is embedded into the `alu` binary and served for
`import ... from 'aluminium'`; `index.d.ts` provides editor types.

```ts
import { signal, Column, Text, Button, run } from 'aluminium';

run({ title: 'Counter', width: 320, height: 220 }, () => {
  const count = signal(0);
  return Column(
    Text(() => `Count: ${count.get()}`).fontSize(28).bold(),
    Button('+1').onClick(() => count.update((c) => c + 1)),
  ).padding(20).gap(12);
});
```

Run with `alu run app.ts` (native widgets) or `alu run app.ts --headless`
(build + validate without a display, for CI). For editor support, map the
module in `tsconfig.json`:
`"paths": { "aluminium": ["packages/aluminium-ts/index.d.ts"] }`.
