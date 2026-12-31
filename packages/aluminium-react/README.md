# @able.online/aluminium-react

React for [Aluminium](https://github.com/lab255/aluminium) apps: components with
hooks that show native windows and controls. It is React itself, with a renderer
for Aluminium where `react-dom` has one for HTML. There is no DOM and no CSS.

> Not on npm yet. Until then use it from [the repository](https://github.com/lab255/aluminium).

```sh
npm install @able.online/aluminium-react @able.online/aluminium-node @able.online/aluminium react
npm install --save-dev typescript @types/react
```

On Bun, take `@able.online/aluminium-bun` instead of `@able.online/aluminium-node`.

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

```sh
bunx alu-bun run app.tsx

npm install --save-dev oxc-transform@~0.165.1   # Node reads no JSX itself
npx alu-node run app.tsx
```

With `dev` in the place of `run`, each save shows in the open window, and
components keep their state (Fast Refresh). That needs `oxc-transform` on Bun too.

`tsconfig.json` needs `"jsx": "react-jsx"`, and `"module": "NodeNext"`.

## React's version

React 19.3, any patch release. The renderer uses `react-reconciler` 0.34, which
goes with React 19.3 and no other minor version, so a new minor version of React
needs a new version of this package.

## More

[The guide to React](https://github.com/lab255/aluminium/blob/main/docs/REACT.md) ·
[Widgets](https://github.com/lab255/aluminium/blob/main/docs/WIDGETS.md) ·
[Theming](https://github.com/lab255/aluminium/blob/main/docs/THEMING.md)

MIT licence; `THIRD_PARTY_NOTICES.md` has React's.
