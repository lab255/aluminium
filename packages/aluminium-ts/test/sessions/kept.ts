// `keep` and `onReload` in an app that is not in dev mode, for kept.json.
import { keep, onReload, run, signal, ui } from 'aluminium';

const log = signal('');
const say = (text: string) => log.set(`${log.peek()} ${text}`.trim());

const make = () => {
  say('made');
  return { tick: () => {} };
};
const options = {
  bind: (kept: { tick: () => void }) => {
    say('bound');
    kept.tick = () => say('tick');
    return () => say('unbound');
  },
  dispose: () => say('disposed'),
};
const kept = keep('early', make, options);
onReload(() => say('ended'));
say('loaded');

run({ title: 'Kept' }, () => {
  say('built');
  return ui.VStack(
    {},
    ui.Text({ text: log }),
    ui.Button({ label: 'Tick', onInvoke: () => kept.tick() }),
    ui.Button({ label: 'Again', onInvoke: () => say(String(keep('early', make, options) === kept)) }),
    // Dev mode wraps the timers.
    ui.Button({ label: 'Host', onInvoke: () => say(String(/generation/.test(String(setTimeout)))) }),
    ui.Button({ label: 'Late', onInvoke: () => void keep('late', make, options) }),
  );
});
