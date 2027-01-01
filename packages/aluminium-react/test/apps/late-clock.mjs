// A clock that nobody stops, of 1 ms: it ticks on for as long as there is a worker.
import { createElement as h, useEffect, useState } from 'react';
import { Page, run, Text } from '@able.online/aluminium-react';
import { offer } from './tools.mjs';

function Clock() {
  const [time, setTime] = useState(0);
  useEffect(() => void setInterval(() => setTime((t) => t + 1), 1), []);
  return h(Page, null, h(Text, null, 'at ', time));
}
run({ title: 'Clock', width: 320, height: 220 }, h(Clock));
offer({});
