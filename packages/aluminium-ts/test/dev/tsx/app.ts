// Modules in `.tsx` files are replaced like the others. What is in them is
// TypeScript: what JSX becomes needs a package.
import { run, ui } from 'aluminium';
import { label } from './label.tsx';
import { Throw } from './throw.tsx';

run({ title: 'TSX' }, () => ui.VStack({}, ui.Text({ text: label }), Throw()));
