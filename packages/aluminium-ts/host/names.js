// The names an app may import this package by. Both are the module that the
// worker runs, which holds the runtime; so an app under one name may use a
// library that imports the other.

/** The package on npm. The second name is the short one, of before that. */
export const PACKAGE = '@able.online/aluminium';
export const NAMES = [PACKAGE, 'aluminium'];

/** A specifier for the package or for a file in it. */
export const SPECIFIER = new RegExp(`^(?:${NAMES.map((n) => n.replaceAll('.', '\\.')).join('|')})(/.*)?$`);

/**
 * The URL that `specifier` means, if it names the package or a file in it,
 * and null if not. `module` is the URL of index.js.
 */
export function inPackage(specifier, module) {
  const found = SPECIFIER.exec(specifier);
  if (!found) return null;
  return found[1] ? new URL(`.${found[1]}`, module).href : module;
}
