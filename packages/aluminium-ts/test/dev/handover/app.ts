// A window whose content somebody else keeps, and goes on with when the code is
// replaced, as the React package does in dev mode.
import { __renderer as seam, run, useWindow } from 'aluminium';

const version = 'one';
const value = 1;
const cannot = '';

// The same object in each version, with what the last one gave it.
const lasting: any = seam.lasting(
  () => ({ madeBy: version, value }),
  (it: any) => {
    let other = value;
    return () => ([it.value, other] = [other, it.value]);
  },
);

const content = () => {
  const window = useWindow();
  const it: any = {
    version,
    saves: 0,
    node: null,
    view: () => seam.component('Text', { text: `${version}, saves: ${it.saves}, ${lasting.value} of ${lasting.madeBy}` }),
    ends: () => window.setTitle(`ended by ${version}`),
    open(id: number, win: any) {
      it.node = seam.mount(it.view(), win);
      seam.place(id, undefined, it.node, null);
    },
    close: () => seam.forget(it.node),
    trial() {
      if (cannot) throw new Error(`${cannot} ${lasting.value}`);
    },
    follows: (old: any) => old.version !== undefined,
    take(old: any, anew: boolean) {
      it.node = old.node;
      it.saves = anew ? 0 : old.saves + 1;
      // A clean-up of the version before.
      old.ends();
    },
    shown() {
      seam.patch(it.node, it.view());
      return version === 'three' ? ['<Part>'] : [];
    },
  };
  return seam.outside(it);
};

run({ title: 'Hand over' }, () => content());
