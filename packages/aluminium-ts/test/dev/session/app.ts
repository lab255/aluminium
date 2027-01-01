import { run, ui } from 'aluminium';
import { text } from './text.ts';

run({ title: 'Session' }, () => ui.VStack({}, ui.Text({ text })));
