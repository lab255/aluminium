// Loads the aluminium-node addon (crates/aluminium-node) for this platform:
// from the @able.online/aluminium-node-<platform> package npm installed, a binary staged
// in npm/<platform>/, or a Cargo build in the repository's target/. Set
// ALUMINIUM_NODE_ADDON to load a specific file. Works on the main thread
// and in workers (the addon is context-aware).

import { findNativeLibrary, loadFailure } from './host.js';

let addon = null;

/** The addon's exports (loaded once per thread). */
export function loadNative() {
  if (addon) return addon;
  const path = findNativeLibrary({
    env: 'ALUMINIUM_NODE_ADDON',
    scope: '@able.online/aluminium-node',
    file: 'aluminium.node',
    stem: 'aluminium_node',
    packageUrl: import.meta.url,
  });
  const module = { exports: {} };
  try {
    process.dlopen(module, path);
  } catch (e) {
    throw loadFailure(e, path);
  }
  addon = module.exports;
  return addon;
}
