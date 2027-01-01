# @able.online/aluminium-react

React for [Aluminium](https://github.com/lab255/aluminium) apps: components with
hooks that show native windows and controls. It is React itself, with a renderer
for Aluminium where `react-dom` has one for HTML. There is no DOM and no CSS.

> A pre-release: `@next` takes the newest one.

In an empty folder, `package.json`:

```json
{
  "private": true,
  "type": "module",
  "scripts": {
    "dev": "alu-node dev app.tsx",
    "start": "alu-node run app.tsx",
    "check": "tsc"
  }
}
```

```sh
npm install @able.online/aluminium-react@next @able.online/aluminium-node@next @able.online/aluminium@next react@~19.3.0
npm install --save-dev oxc-transform@~0.165.1 typescript @types/react@~19.3.0
```

`app.tsx`:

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

`tsconfig.json`, for the editor and `npm run check`:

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

```sh
npm run dev     # the window, and each save shows in it: components keep their state (Fast Refresh)
npm start       # without that
npm start -- --headless   # build and check it without a window, for CI
```

**Import your own files by their whole name:** `import { Row } from './Row.tsx'`.
Node runs the files as they are, so there is no `./Row.js`, and it does not guess an ending.

Plain `node app.tsx` stops at `Unknown file extension ".tsx"`: `alu-node` is what
starts the app, and `oxc-transform` compiles its JSX.

**On Bun** (1.3.4 or later, on Windows for arm64 1.4 or later) install with `bun add` and
`bun add --dev`, take `@able.online/aluminium-bun@next` instead of
`@able.online/aluminium-node@next`, and write
`alu-bun` for `alu-node` in the scripts. `bun run dev` needs `oxc-transform`, `bun run start` does not.

**With `alu`**, the command of Aluminium, nothing has to be installed: `alu dev app.tsx`.
It has React and this package in it.

Node has to be 22.18 or later. Linux needs GTK 4, libadwaita and WebKitGTK:
[systems](https://github.com/lab255/aluminium/blob/main/packages/aluminium-node/README.md#systems).

## React's version

React 19.3, any patch release. The renderer uses `react-reconciler` 0.34, which
goes with React 19.3 and no other minor version, so a new minor version of React
needs a new version of this package. With another one the app does not start, and the
error names the React to install.

## More

[The guide to React](https://github.com/lab255/aluminium/blob/main/docs/REACT.md) ·
[Widgets](https://github.com/lab255/aluminium/blob/main/docs/WIDGETS.md) ·
[Theming](https://github.com/lab255/aluminium/blob/main/docs/THEMING.md)

MIT licence; `THIRD_PARTY_NOTICES.md` has React's.
