// A window whose content somebody else keeps, as the React package does.
import { __renderer as seam, run, Text } from 'aluminium';

const log: string[] = ((globalThis as { log?: string[] }).log ??= []);
const version = 'one';

const content = () => {
  let shown: any;
  return seam.outside({
    open(id: number, win: any) {
      shown = seam.mount(seam.component('Text', { text: `${version}, after: ${log.join(', ') || 'none'}` }), win);
      seam.place(id, undefined, shown, null);
    },
    close() {
      seam.forget(shown);
      log.push(version);
    },
  });
};

run({ title: 'Outside' }, () => content());
