import { createElement as h, StrictMode, useEffect, useState } from 'react';
import { Button, Page, run, Text } from '@able.online/aluminium-react';
import { log, offer } from './tools.mjs';

function Counter() {
  const [count, setCount] = useState(0);
  useEffect(() => {
    log.push('set up');
    return () => log.push('clean up');
  }, []);
  return h(Page, null,
    h(Text, { role: 'largeTitle' }, 'Count: ', count),
    h(Button, {
      label: '+1',
      onInvoke() {
        log.push('call');
        setCount(count + 1);
      },
    }));
}
const root = run({ title: 'Counter', width: 320, height: 220 }, h(StrictMode, null, h(Counter)));
offer({ unmount: () => root.render(null) });
