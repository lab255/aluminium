// For a file that has a hook, by its look, and names no React: a hook of the signals
// API looks the same. It tells its hooks here, and React is not loaded for that. Once
// React is there (refresh.js of the package hears of it by `now.js`), so are they.
let real = null;
/** What the files with the mark `last` told before. */
let waiting = [];
let last = -1;
const later = (mark, f) => {
  if (mark !== last) [last, waiting] = [mark, []];
  waiting.push(f);
};

/** React's own `register` and `sign`. */
export function begin(it) {
  if (real !== null) return;
  real = it;
  for (const f of waiting.splice(0)) f();
}
export const register = (type, id, mark) => (real === null ? later(mark, () => real.register(type, id, mark)) : real.register(type, id, mark));

/** A function of the component or hook that is to be known: called with it, how its
 *  hooks are; and without, by each of its renders. */
export function sign(mark) {
  let its = real?.sign() ?? null;
  return (type, ...how) => {
    if (its !== null) return its(type, ...how);
    if (type === undefined) return undefined; // it renders, but not in React
    if (real !== null) return (its = real.sign())(type, ...how);
    later(mark, () => void (its = real.sign())(type, ...how));
    return type;
  };
}
