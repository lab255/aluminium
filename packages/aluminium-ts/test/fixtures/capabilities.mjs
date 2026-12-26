// Says what its backend can do (host-lifecycle.mjs, and
// crates/aluminium-js/tests/ui.rs on QuickJS).
import { capabilities, Column, run, Text } from 'aluminium';

let built = 0;
run({ title: 'Capabilities' }, () => {
  built++;
  return Column(
    Text(() => `${capabilities.cellGrid ? 'a grid' : 'no grid'}, ${capabilities.statusItems ? '' : 'no '}status items`),
    Text(built === 1 ? 'built once' : 'built again'),
  );
});
