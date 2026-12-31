// The views that fill the space left in their column or row, on the real core, as
// React says them and as `ui.*` does with signals: a said `grow` wins, 0 too, then a
// said size; and taken back, the view fills again. In Rust:
// crates/aluminium-core/tests/filling_views.rs.
import { assert, open, test, widgets } from './kit.mjs';

const KINDS = ['CellGrid', 'List', 'LogView', 'SplitView', 'Table', 'WebView'];
/** Of each view in the app only the first widget has the size. */
const size = (s) => widgets(s)[0].frame.slice(2);

for (const [api, kinds] of [['react', KINDS], ['ui', [...KINDS, 'Scroll']]]) {
  for (const [line, along, across, filled] of [['column', 'height', 'width', 300], ['row', 'width', 'height', 500]]) {
    test(`${api}: in a ${line} a said grow wins over a size, and a size over filling`, async () => {
      for (const kind of kinds) {
        const query = `fills.mjs?kind=${kind}&with=${api}${line === 'row' ? '&row' : ''}`;
        const main = (s) => size(s)[line === 'row' ? 0 : 1];
        const steps = [
          [{}, filled],
          [{ [along]: 120 }, 120],
          [{}, filled],
          [{ [along]: 120, grow: 1 }, filled],
          [{ [along]: 120, grow: 0 }, 120],
          [{ [along]: 120, grow: true }, filled],
          [{ [along]: 120, grow: false }, 120],
          [{ [across]: 90 }, filled],
        ];
        // The builder is made with them: it follows no signal.
        const live = kind === 'Scroll' ? null : await open(query);
        const shown = async (said) => {
          if (live === null) return main(await open(`${query}&props=${JSON.stringify(said)}`));
          await live.app('set', said);
          return main(live);
        };
        for (const [said, expected] of steps) {
          if (live === null && typeof said.grow === 'boolean') continue;
          assert.equal(await shown(said), expected, `${kind} ${JSON.stringify(said)}`);
        }
        const its = await shown({ grow: 0 });
        assert.ok(its < filled, `${kind} with a grow of 0: ${its}`);
        assert.equal(await shown({ grow: undefined }), filled, `${kind}, taken back`);
        // Said from the start, too.
        for (const said of [{ [along]: 120 }, { [along]: 120, grow: 0 }]) {
          assert.equal(main(await open(`${query}&props=${JSON.stringify(said)}`)), 120, `${kind}, first ${JSON.stringify(said)}`);
        }
      }
    });
  }

  test(`${api}: all that is in a window has its height, whatever it says`, async () => {
    for (const kind of kinds) {
      for (const said of [{}, { height: 120 }]) {
        const s = await open(`fills.mjs?kind=${kind}&with=${api}&root&props=${JSON.stringify(said)}`);
        assert.equal(size(s)[1], 400, `${kind} ${JSON.stringify(said)}`);
      }
    }
  });
}
