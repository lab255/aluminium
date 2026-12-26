// A host-lifecycle fixture: an app that leaves a scope behind, which the
// suite must see.
import { createScope, run, Text } from 'aluminium';

createScope();
run({ title: 'Leak', width: 240, height: 120 }, () => Text('a scope of its own'));
