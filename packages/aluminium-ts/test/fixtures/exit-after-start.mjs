// A host-lifecycle fixture for native runs: the app's worker exits (code 7)
// 300 ms after its window opened, while the main thread is in the native
// loop.
import { Column, Text, run } from 'aluminium';

run({ title: 'Exit after start', width: 240, height: 120 }, () => {
  setTimeout(() => process.exit(7), 300);
  return Column(Text('leaving soon')).padding(20);
});
