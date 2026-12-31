// A text area, an image, a shape, and boxes in a scroll view in a real window, for test/native.mjs. The
// app answers each edit with another text, and the font changes with it. A click on a
// box changes its look, and not what is in it.
import { createElement as h, useState } from 'react';
import { Box, Image, run, Scroll, Shape, Spacer, Text, TextArea, VStack } from '@able.online/aluminium-react';

function Boxes() {
  const [n, setN] = useState(0);
  const look = n % 2 ? { background: '#33cc33', cornerRadius: { topLeft: 12 }, shadow: { color: '#000000', blur: 4 }, borderColor: '#111111', borderWidth: 2 } : { background: '#cccc33', cornerRadius: 8, opacity: 0.8 };
  return h(Scroll, { height: 80, grow: false, scrollBars: 'overlay' },
    h(Box, { padding: 8, gap: 4, align: 'start', ...look, onInvoke: () => setN(n + 1), onHover() {}, onKeyDown() {} }, h(Text, null, `clicked ${n}`), h(Spacer, { size: 40 }), h(Box, { key: 'low', height: 60, shrink: 0 }, 'below')));
}
function App() {
  const [text, setText] = useState('first');
  const [n, setN] = useState(0);
  const edit = (now) => (setText(now.toUpperCase()), setN(n + 1));
  return h(VStack, { grow: true },
    h(TextArea, { a11yLabel: 'Area', grow: true, width: '100%', fontSize: 13 + n, tabKey: n ? 'insertsTab' : undefined, text, onInput: edit }),
    h(Image, { symbol: 'star', width: 20, height: 20 }),
    h(Shape, { path: { viewBox: [8, 8], d: `M 0 0 L 8 ${8 - n} L 0 8 Z` }, fill: n ? '#cc3333' : '#3333cc', width: 40, height: 40 }),
    h(Boxes));
}
run({ title: 'Views', width: 400, height: 400 }, h(App));
