// A text area, an image and a shape in a real window, for test/native.mjs. The
// app answers each edit with another text, and the font changes with it.
import { createElement as h, useState } from 'react';
import { Image, run, Shape, TextArea, VStack } from '@able.online/aluminium-react';

function App() {
  const [text, setText] = useState('first');
  const [n, setN] = useState(0);
  const edit = (now) => (setText(now.toUpperCase()), setN(n + 1));
  return h(VStack, { grow: true },
    h(TextArea, { a11yLabel: 'Area', grow: true, width: '100%', fontSize: 13 + n, tabKey: n ? 'insertsTab' : undefined, text, onInput: edit }),
    h(Image, { symbol: 'star', width: 20, height: 20 }),
    h(Shape, { path: { viewBox: [8, 8], d: `M 0 0 L 8 ${8 - n} L 0 8 Z` }, fill: n ? '#cc3333' : '#3333cc', width: 40, height: 40 }));
}
run({ title: 'Views', width: 400, height: 300 }, h(App));
