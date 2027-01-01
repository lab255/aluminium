// A component of the catalogue: ui.js has one line for each kind.
import { React } from './version.js';
import { __renderer as seam } from '@able.online/aluminium';
import { SLOT, THEME } from './renderer.js';

const { createContext, createElement, use } = React;

/** The theme of a `ThemeScope` for the components directly in it, or null. */
export const ThemeContext = createContext(null);

/**
 * The function component of the `kind`. Its element is one of the renderer's,
 * whose children are those of its main slot. Another slot is a prop, and is
 * shown by an element of its own in there.
 */
export function host(kind) {
  const { all, main } = seam.slots(kind);
  function Component(props) {
    const theme = use(ThemeContext);
    if (theme === null && (main !== null || all.length === 0)) return createElement(kind, props);
    const given = { ...props };
    if (theme !== null) given[THEME] = theme.theme;
    let { children } = given;
    if (main === null && all.length > 0) {
      if (children !== undefined && children !== null) {
        throw new seam.Refusal(`<${kind}> takes its views as props: ${all.map((s) => s.name).join(', ')}`);
      }
      children = [];
      for (const { name } of all) {
        if (given[name] !== undefined) children.push(createElement(SLOT, { key: name, name }, given[name]));
        delete given[name];
      }
    }
    // The theme is of what is directly in the scope: what is in that inherits it.
    if (theme !== null && children !== undefined && kind !== 'Text') children = createElement(ThemeContext, { value: null }, children);
    given.children = children;
    return createElement(kind, given);
  }
  Object.defineProperty(Component, 'name', { value: kind });
  return Component;
}
