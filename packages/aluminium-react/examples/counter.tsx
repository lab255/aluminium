// Counter, in React: the twin of examples/counter.ts, which says why the
// layout is as it is. The two show the same widgets.
//
// On Bun:   bun ../aluminium-bun/bin/alu-bun.js run examples/counter.tsx
// On Node:  npm run build:examples
//           node ../aluminium-node/bin/alu-node.js run dist/counter.js
// Without a window: the same, with --headless.

import { Button, HStack, Page, run, signal, Text, useSignal, VStack } from '@able.online/aluminium-react';

// The count is the app's: the window and the menu bar both use it. What only
// one component uses is `useState`'s; a signal is for what is outside of them.
const count = signal(0);
const add = (n: number) => count.update((c) => c + n);
const reset = () => count.set(0);

function Counter() {
  const n = useSignal(count);
  return (
    <Page>
      <VStack grow align="center" justify="center" gap="group">
        <Text role="largeTitle" a11yLabel="Count">{n}</Text>
        <HStack gap="button">
          <Button label="−1" onInvoke={() => add(-1)} />
          <Button label="Reset" enabled={n !== 0} onInvoke={reset} />
          <Button label="+1" onInvoke={() => add(1)} />
        </HStack>
      </VStack>
    </Page>
  );
}

run({
  title: 'Counter',
  width: 360,
  height: 220,
  minWidth: 340,
  minHeight: 200,
  commands: {
    standard: true,
    groups: [{
      group: { title: 'Count' },
      items: [
        { id: 'count.increment', title: 'Increment', shortcut: 'primary+=', onInvoke: () => add(1) },
        { id: 'count.decrement', title: 'Decrement', shortcut: 'primary+-', onInvoke: () => add(-1) },
        // The window's options are not a component's: what changes in them is a closure over signals.
        { id: 'count.reset', title: 'Reset', shortcut: 'primary+r', enabled: () => count.get() !== 0, onInvoke: reset },
      ],
    }],
  },
}, <Counter />);
