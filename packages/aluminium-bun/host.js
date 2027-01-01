// The shared host code from the `@able.online/aluminium` package (packages/aluminium-ts):
// the worker-model runner, the platform table and dev mode. In the repository
// it is the sibling directory; installed from npm it is a dependency. Which of
// the two is decided by looking, not by trying: an error in the code, or a
// package that is missing, is then reported as what it is.

import { existsSync } from 'node:fs';

const sibling = new URL('../aluminium-ts/host/', import.meta.url);
const inRepository = existsSync(new URL('runner.js', sibling));
const own = (file) => import(new URL(file, sibling).href);

const runner = await (inRepository ? own('runner.js') : import('@able.online/aluminium/host/runner.js'));
const platform = await (inRepository ? own('platform.js') : import('@able.online/aluminium/host/platform.js'));

const winui = await (inRepository ? own('winui.js') : import('@able.online/aluminium/host/winui.js'));

export const { runEntry, openEntry } = runner;
export const { winuiArgument } = winui;

/** The `winui` command. */
export const winuiCli = () => (inRepository ? own('winui-stage.js') : import('@able.online/aluminium/host/winui-stage.js'));
export const { bunFault, findNativeLibrary, loadFailure, currentPlatform, cdylibName, PLATFORMS } = platform;

/** The shared part of `dev.js`. */
export const devShared = () => (inRepository ? own('dev-mode.js') : import('@able.online/aluminium/host/dev-mode.js'));

/** The `dev` command. */
export const devCli = () => (inRepository ? own('dev-cli.js') : import('@able.online/aluminium/host/dev-cli.js'));
