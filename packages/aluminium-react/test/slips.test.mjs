// A prop that a component does not have: the error says which one may be meant.
import { assert, open, sound, test, widgets } from './kit.mjs';

const SAID = [
  ['Button', 'onClick', ": did you mean 'onInvoke'?"],
  ['Button', 'disabled', ": did you mean its opposite, 'enabled'?"],
  ['Button', 'style', ": 'width', 'margin' and the like are props of their own"],
  ['Button', 'className', ": 'width', 'margin' and the like are props of their own"],
  ['Button', 'lable', ": did you mean 'label'?"],
  ['Button', 'oninvoke', ": did you mean 'onInvoke'?"],
  ['TextInput', 'onChange', ": did you mean 'onInput'?"],
  ['TextInput', 'value', ": did you mean 'text'?"],
  ['Checkbox', 'onChange', ": did you mean 'onToggle'?"],
  ['Select', 'onChange', ": did you mean 'onSelect'?"],
  // Nothing is like it, or does the same.
  ['Button', 'frobnicate', ''],
  ['Text', 'onClick', ''],
  ['Text', 'disabled', ''],
  ['Section', 'style', ''],
  // Names of every object are no props.
  ['Button', 'constructor', ''],
];

test('a prop that is not there: what others call so, or what is written like it', async () => {
  const s = await open('slips.mjs');
  for (const [kind, name, tail] of SAID) {
    await s.app('show', kind, { [name]: 'x' });
    assert.equal(widgets(s).find((w) => w.text)?.text, `<${kind}> has no prop '${name}'${tail}`);
  }
  await sound(s, (await s.app('told')).filter(([kind]) => kind === 'error'));
});

test('a letter left out: each prop of each kind is found again, and nothing is named that is none', async () => {
  const s = await open('slips.mjs');
  const { tried, wrong } = await s.app('slips');
  assert.ok(tried > 300, `${tried}`);
  assert.deepEqual(wrong, []);
});
