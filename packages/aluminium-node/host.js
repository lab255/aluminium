// The shared host code from the `@able.online/aluminium` package (packages/aluminium-ts):
// the worker-model runner and the platform table. Installed from npm it is a
// dependency; in the repository it is the sibling directory.

let shared;
try {
  shared = {
    ...(await import('@able.online/aluminium/host/runner.js')),
    ...(await import('@able.online/aluminium/host/platform.js')),
  };
} catch {
  shared = {
    ...(await import('../aluminium-ts/host/runner.js')),
    ...(await import('../aluminium-ts/host/platform.js')),
  };
}

export const { runEntry, openEntry, findNativeLibrary, currentPlatform, cdylibName, PLATFORMS } = shared;
