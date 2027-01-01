# @able.online/aluminium-bun

Runs [Aluminium](https://github.com/lab255/aluminium) apps on Bun: native
windows and controls (AppKit, GTK 4, Win32) for an app in TypeScript, without a
browser. The windows are on the main thread and the app's code is in a worker, so
a busy app does not freeze its windows.

> Not on npm yet. Until then use it from [the repository](https://github.com/lab255/aluminium).

```sh
bun add @able.online/aluminium @able.online/aluminium-bun
```

`app.ts`:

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
bunx --no-install alu-bun run app.ts              # in a window
bunx --no-install alu-bun run app.ts --headless   # build and check it without one, for CI
bunx --no-install alu-bun dev app.ts              # show each save in the open window
```

Bun 1.3.4 or later, and 1.4 or later with WinUI or on Windows for arm64. It runs `.ts` and `.tsx` files as they are.

From code, `run(entry)` does what the command does, and `open(entry)` starts the
app without a window for a test that clicks and types:

```js
import { open } from '@able.online/aluminium-bun';

const app = await open('app.ts');
const dump = app.command({ cmd: 'dump' });
await app.close();
```

## Systems

macOS 14 or later, Windows, and Linux with glibc, on x64 and arm64. The oldest
macOS it is tested on is 15. On Linux: Ubuntu 24.04, Debian 13, Fedora 40, or
later, or another one with GTK 4.14, libadwaita 1.5 and WebKitGTK 6.0. They have
to be installed:

```sh
sudo apt install libgtk-4-1 libadwaita-1-0 libwebkitgtk-6.0-4   # Debian, Ubuntu
sudo dnf install gtk4 libadwaita webkitgtk6.0                   # Fedora
```

On macOS the controls have the look of the system that the program was built for,
and that program is Bun: Bun 1.3 is built for macOS 15, so the look is the one from
before macOS 26. A Node that is built for a newer system shows the newer one.

On Windows, `--winui` or `run('app.ts', { windows: { winui: true } })` asks for
Microsoft's WinUI controls, as a preview. Your app then ships Microsoft's runtime,
which `bunx --no-install alu-bun winui stage` puts into its folder:
[how](https://github.com/lab255/aluminium/blob/main/docs/WINUI.md#turn-it-on).

The library for your system is a package of its own, `@able.online/aluminium-bun-<system>`,
which npm installs as an optional dependency. If it is missing, the error says
why.

## More

[TypeScript](https://github.com/lab255/aluminium/blob/main/docs/TYPESCRIPT.md) ·
[React](https://github.com/lab255/aluminium/blob/main/docs/REACT.md) ·
[Widgets](https://github.com/lab255/aluminium/blob/main/docs/WIDGETS.md) ·
[Theming](https://github.com/lab255/aluminium/blob/main/docs/THEMING.md)

MIT licence.
