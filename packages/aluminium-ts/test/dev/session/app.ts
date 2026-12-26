import { run, ui } from 'aluminium';
import { text } from './text';

run({ title: 'Session' }, () => ui.VStack({}, ui.Text({ text })));
