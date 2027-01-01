// Three state libraries as they are on npm, each in a small component:
// `libraries.mjs?with=<name>`.
import { createElement as h, StrictMode, useEffect, useState } from 'react';
import { Button, run, Text, VStack } from '@able.online/aluminium-react';
import { log, offer, params } from './tools.mjs';

const name = params.get('with');
const api = {};
/** By its name, or where the test has put it for a host that finds no packages. */
const library = (name) => import(params.has('bundles') ? `${params.get('bundles')}/${name.split('/').at(-1)}.js` : name);
const libraries = {
  async jotai() {
    const { atom, createStore, Provider, useAtom, useAtomValue } = await library('jotai');
    const store = createStore();
    const count = atom(0);
    const double = atom((get) => get(count) * 2);
    api.outside = () => store.set(count, (n) => n + 10);
    api.state = () => store.get(count);
    // Set up and ended by whoever uses it.
    count.onMount = () => {
      log.push('mounted');
      return () => log.push('unmounted');
    };
    function Uses() {
      const [n, set] = useAtom(count);
      return h(VStack, null, h(Text, null, `is ${n}, twice ${useAtomValue(double)}`), h(Button, { label: '+1', onInvoke: () => set((n) => n + 1) }));
    }
    return h(Provider, { store }, h(Uses));
  },
  async zustand() {
    const { create } = await library('zustand');
    const use = create((set) => ({ n: 0, add: (by) => set((s) => ({ n: s.n + by })) }));
    api.outside = () => use.getState().add(10);
    api.state = () => use.getState().n;
    const subscribe = use.subscribe;
    function Uses() {
      const n = use((s) => s.n);
      const add = use((s) => s.add);
      useEffect(() => subscribe(() => log.push('heard')), []);
      return h(VStack, null, h(Text, null, `is ${n}, twice ${n * 2}`), h(Button, { label: '+1', onInvoke: () => add(1) }));
    }
    return h(Uses);
  },
  async query() {
    const { QueryClient, QueryClientProvider, useMutation, useQuery } = await library('@tanstack/react-query');
    let server = 0;
    const client = new QueryClient();
    api.outside = () => ((server += 10), client.invalidateQueries());
    api.state = () => server;
    api.observers = () => client.getQueryCache().find({ queryKey: ['n'] })?.getObserversCount() ?? 0;
    function Uses() {
      const { data, isPending } = useQuery({ queryKey: ['n'], queryFn: async () => (log.push('asked'), server) });
      const add = useMutation({ mutationFn: async () => ++server, onSuccess: () => client.invalidateQueries() });
      return h(VStack, null, h(Text, null, isPending ? 'asking…' : `is ${data}, twice ${data * 2}`), h(Button, { label: '+1', onInvoke: () => add.mutate() }));
    }
    return h(QueryClientProvider, { client }, h(Uses));
  },
};
const element = await libraries[name]();
function App() {
  const [there, setThere] = useState(true);
  api.leave = () => setThere(false);
  return there ? element : h(Text, null, 'gone');
}
run({ title: name, width: 300, height: 200 }, h(StrictMode, null, h(App)));
offer({ ...api, leave: () => api.leave() });
