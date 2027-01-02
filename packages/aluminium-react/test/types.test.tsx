// What the types take and what they refuse. Each `@ts-expect-error` has to be one.
import { StrictMode, useRef, useState, type ReactNode } from 'react';
import {
  Box, Button, CellGrid, cellStyle, cellWidth, Checkbox, createPortal, DatePicker, Dialog, Field, flushSync, Form, Image, List, LogView, NavigationSplit, Page, RowStore, run, Scroll, Section, Select, Shape, Sidebar, signal, Slider, Spacer,
  StatusBar, Table, Tabs, Text, TextArea, TextInput, ThemeScope, useBreakpoint, useSignal, useWindow, useWindowSize, VStack, WebView,
  type CellGridHandle, type CellInput, type CellSize, type Handle, type ListProps, type RowsHandle, type TableColumn, type TableSort,
} from '@able.online/aluminium-react';

const count = signal(0);
const name = signal('');

export function Takes({ children }: { children?: ReactNode }) {
  const [text, setText] = useState('');
  const [day, setDay] = useState<string | null>('2026-12-30');
  const field = useRef<Handle>(null);
  const n: number = useSignal(count);
  const { width }: { width: number } = useWindowSize();
  const at: 'compact' | 'medium' | 'expanded' = useBreakpoint();
  useWindow().setTitle(`${n} ${width} ${at}`);
  const four: number = flushSync(() => 4);
  return (
    <Page>
      <Text role="largeTitle">Count: {n}{four > 3 && ' more'}{[1, ' two']}</Text>
      <Text text="as a prop" />
      <Text text={name} />
      <Form>
        <Section title="Section">
          <Field label="Name"><TextInput ref={field} autoFocus text={text} onInput={setText} /></Field>
          <Field label="Left alone"><TextInput defaultText="first" onInput={(t: string) => void t.length} /></Field>
          <Field label="A signal's"><TextInput text={name} /></Field>
        </Section>
      </Form>
      <Checkbox label="On" defaultChecked onToggle={(on: boolean) => void on} />
      <Select items={['a', 'b']} selected={1} onSelect={(i: number) => void i} />
      <Slider min={0} max={10} defaultValue={3} />
      <DatePicker value={day} onChange={setDay} />
      <Button key={1} label="Focus" enabled={n > 0} onInvoke={() => field.current?.focus()} />
      <StatusBar leading={<Text>left</Text>} trailing={['right', <Text key="r">most</Text>]} />
      <NavigationSplit sidebar={<Text>side</Text>} detail="bare" defaultDetailShown />
      <Tabs tabs={[{ title: 'One' }]} defaultSelected="one"><Text>one</Text></Tabs>
      <ThemeScope theme="fluent"><Button label="Fluent" /></ThemeScope>
      <Dialog title="Sure?" toolbar="active" actions={[{ title: 'Yes' }]} onClose={(action: number | null) => void action}>text</Dialog>
      <VStack gap="group">{children}{null}{false}{text && <Text>{text}</Text>}{[1, 2].map((i) => <Text key={i}>{i}</Text>)}</VStack>
      {field.current && createPortal(<Text>there</Text>, { in: field.current, slot: 'content' })}
      <LogView ref={(handle) => handle?.append('line')} />
      <WebView url="app://index.html" keys="pageFirst" ref={(handle) => handle?.reload()} onDownloadsMissed={(m) => m.reason === 'dropped' && m.count > 1} />
    </Page>
  );
}

const prompt = cellStyle({ foreground: 'green', bold: true });
export function Grids() {
  const grid = useRef<CellGridHandle>(null);
  grid.current?.update((frame) => frame.clearAll().put(0, 0, '$', prompt).cursor({ row: 0, column: cellWidth('$') }));
  grid.current?.requestFrame((frame) => frame.scroll(0, 24, 1).title('make'));
  const rows: number = grid.current ? 1 : 0;
  return (
    <VStack>
      <CellGrid ref={grid} label="Terminal" grow={1} autoFocus onInput={(input: CellInput) => void (input.type === 'text' && input.text)} />
      <CellGrid columns={80} rows={24 + rows} mode="readOnly" contextMenu={false} onResize={({ columns }: CellSize) => void columns} onClear={() => {}} />
      <CellGrid contextMenu={[{ title: 'Mine', onInvoke() {} }]} history={0} palette={[]} />
      {/* @ts-expect-error: it has no children */}
      <CellGrid>text</CellGrid>
      {/* @ts-expect-error: what it shows is written through its ref */}
      <CellGrid text="a" />
      {/* @ts-expect-error: a handle is React's ref */}
      <CellGrid handle={grid.current} />
      {/* @ts-expect-error: the handle of a grid is not a list's */}
      <CellGrid ref={(handle: RowsHandle<number> | null) => void handle} />
    </VStack>
  );
}

interface Item {
  id: number;
  name: string;
  done?: boolean;
}
const items: readonly Item[] = [{ id: 1, name: 'one' }];
const store = new RowStore(items);
const one = signal<number | null>(null);
const several = signal<number[]>([]);
const id = (it: Item) => it.id;
const named = (it: Item) => it.name;

export const props: ListProps<Item, number> = { items, rowKey: id, row: named, selection: 1 };
export function Lists() {
  const [key, setKey] = useState<number | null>(null);
  const [keys, setKeys] = useState<number[]>([]);
  const rows = useRef<RowsHandle<number>>(null);
  rows.current?.scrollTo(3, 'center');
  return (
    <VStack>
      <List items={items} rowKey={id} row={named} ref={rows} autoFocus label="Items" buildRows="visible" />
      <List items={store} rowKey={(it) => it.id} row={(it) => ({ title: it.name, detail: 'x' })} selection={key} onSelect={setKey} />
      <List items={items} rowKey={id} row={named} multiSelection={keys} onSelect={(now) => setKeys(now)} onActivate={(now: number[]) => void now} />
      <List items={items} rowKey={id} row={named} selection={one} accessory={(it) => it.done && <Button label={it.name} />} />
      <List items={items} rowKey={id} row={named} multiSelection={several} accessory={null} empty={<Text>none</Text>} />
      <List items={items} rowKey={id} row={named} defaultSelection={1} onSelect={(now) => void (now === 2)} />
      <List items={items} rowKey={id} row={named} defaultMultiSelection={[1]} onSelect={(now) => void now.length} />
      <List items={items} rowKey={id} row={named} selectionMode="multiple" onSelect={(now) => void now.length} contextMenu={[{ title: 'x', onInvoke: (now: number[]) => void now }]} />
      <Sidebar items={[{ key: 'a', title: 'A' }]} selected="a" onSelect={(now: string | null) => void now} footerAction={<Button label="+" />} />
      <Sidebar items={[{ key: 'a', title: 'A' }]} defaultSelected="a" />
    </VStack>
  );
}

const columns: readonly TableColumn<Item>[] = [
  { id: 'name', title: 'Name', cell: named, sortBy: (a, b) => a.id - b.id, width: { min: 40 } },
  { id: 'id', cell: (it) => it.id, align: 'end' },
  { id: 'look', cell: (it) => ({ text: it.name, icon: 'star', secondary: true }), view: (it) => it.done && <Button label={it.name} /> },
  { id: 'only', view: (it) => <Text>{it.name}</Text> },
  { id: 'none', cell: named, view: null },
];
const sorted = signal<TableSort | null>(null);
export function Tables() {
  const [sort, setSort] = useState<TableSort | null>(null);
  const [keys, setKeys] = useState<number[]>([]);
  const rows = useRef<RowsHandle<number>>(null);
  return (
    <VStack>
      <Table items={items} rowKey={id} columns={columns} ref={rows} label="Items" disabled={(it) => !!it.done} rowTestId={named} />
      <Table items={store} rowKey={(it) => it.id} columns={[{ id: 'a', cell: (it) => it.name, view: (it) => it.name }]} sort={sort} onSort={setSort} />
      <Table items={items} rowKey={id} columns={columns} sort={sorted} multiSelection={keys} onSelect={setKeys} />
      <Table items={items} rowKey={id} columns={columns} defaultSort={{ column: 'name', direction: 'descending' }} selection={1} onSelect={(now) => void (now === 2)} />
      <Table items={items} rowKey={id} columns={columns} layout={[{ id: 'name', width: 90 }]} onColumnsChange={(now) => void now[0]?.width} reorderableColumns />
      <Table items={items} rowKey={id} columns={columns} defaultLayout={[{ id: 'name' }]} empty={<Text>none</Text>} />
    </VStack>
  );
}

export function Views() {
  const [text, setText] = useState('');
  const area = useRef<Handle>(null);
  area.current?.focus();
  return (
    <VStack>
      <TextArea ref={area} autoFocus grow text={text} onInput={setText} onFocus={(on: boolean) => void on} fontSize={14} borderless tabKey="insertsTab" scrollBars="overlay" fontFamily="mono" />
      <TextArea defaultText="first" enabled={false} a11yLabel="Left alone" width="100%" contextMenu />
      <TextArea text={name} contextMenu={[{ title: 'x', onInvoke() {} }]} />
      <Image src="a.png" fit="cover" a11yLabel="A" width={10} height={10} />
      <Image symbol="star" tint={{ system: 'accent' }} />
      <Image src={name} ref={(handle) => handle?.focus()} />
      <Shape path={{ viewBox: [8, 8], d: 'M 0 0 L 8 8' }} fill="#336699" stroke={{ color: '#336699', width: 1 }} onPointer={({ phase, x }) => void (phase === 'down' && x > 1)} />
      <Shape path={{ viewBox: [8, 8], d: 'M 0 0' }} fill={null} gradient={{ stops: [[0, '#ffffff'], [1, '#000000']] }} pointerEvents={{ hover: true }} opacity={0.5} />
      <Scroll scrollBars="overlay" height={200}><Text>one</Text></Scroll>
      <Box padding={[8, 4]} gap={4} align="center" justify="space-between" background={{ system: 'accent' }} cornerRadius={{ topLeft: 8 }} shadow={null} onInvoke={() => {}} onKeyDown={({ key, modifiers }) => void (key === 'Enter' && modifiers > 0)}>
        text
        <Spacer />
        <Spacer size={8} />
        <Box ref={area} focusRing="hidden" cornerRadius={4} a11yRole="slider" a11yRange={{ value: 1, min: 0, max: 2 }} onAdjust={(to: number) => void to} onHover={(over: boolean) => void over} />
      </Box>
    </VStack>
  );
}

export const refused = [
  // @ts-expect-error a table needs columns
  <Table items={items} rowKey={id} />,
  // @ts-expect-error a cell is data: its view is a prop of the column
  <Table items={items} rowKey={id} columns={[{ id: 'a', cell: (it) => ({ text: it.name, view: () => <Text>x</Text> }) }]} />,
  // @ts-expect-error a cell is data, not a component
  <Table items={items} rowKey={id} columns={[{ id: 'a', cell: (it) => <Text>{it.name}</Text> }]} />,
  // @ts-expect-error a column shows something
  <Table items={items} rowKey={id} columns={[{ id: 'a' }]} />,
  // @ts-expect-error a direction
  <Table items={items} rowKey={id} columns={columns} sort={{ column: 'name', direction: 'up' }} />,
  // @ts-expect-error either one or several
  <Table items={items} rowKey={id} columns={columns} selection={1} multiSelection={[1]} />,
  // @ts-expect-error a file or a symbol
  <Image fit="cover" />,
  // @ts-expect-error and not both
  <Image src="a.png" symbol="star" />,
  // @ts-expect-error a shape needs its outline
  <Shape fill="#336699" />,
  // @ts-expect-error a text area has no placeholder
  <TextArea placeholder="x" />,
  // @ts-expect-error its text is a prop
  <TextArea>text</TextArea>,
  // @ts-expect-error `default…` is for what the user changes
  <TextArea defaultFontSize={3} />,
  // @ts-expect-error it takes no keys of its own: put it in a box
  <TextArea onKeyDown={() => {}} />,
  // @ts-expect-error a box is clicked as everything here is, with `onInvoke`
  <Box onClick={() => {}} />,
  // @ts-expect-error a colour is hex, or the system's
  <Box background="red" />,
  // @ts-expect-error a scroll view stacks nothing
  <Scroll gap={4} />,
  // @ts-expect-error a spacer has a size, and no width
  <Spacer width={4} />,
  // @ts-expect-error and shows nothing
  <Spacer>text</Spacer>,
  // @ts-expect-error a list needs what names its rows
  <List items={items} row={named} />,
  // @ts-expect-error React's `key` is not what names the rows
  <List items={items} key={id} row={named} />,
  // @ts-expect-error a row is data: its view is a prop of the list
  <List items={items} rowKey={id} row={(it) => ({ title: it.name, accessory: () => <Text>x</Text> })} />,
  // @ts-expect-error a row is data, not a component
  <List items={items} rowKey={id} row={(it) => <Text>{it.name}</Text>} />,
  // @ts-expect-error either one or several
  <List items={items} rowKey={id} row={named} selection={1} multiSelection={[1]} />,
  // @ts-expect-error the key's type
  <List items={items} rowKey={id} row={named} selection="one" />,
  // @ts-expect-error its rows are no children
  <List items={items} rowKey={id} row={named}><Text>x</Text></List>,
  // @ts-expect-error a prop that no button has
  <Button label="x" onClick={() => {}} />,
  // @ts-expect-error a button without its label
  <Button />,
  // @ts-expect-error a button shows no children
  <Button label="x">x</Button>,
  // @ts-expect-error a value, not a closure: that is of the signals API
  <Button label={() => 'x'} />,
  // @ts-expect-error no such role
  <Text role="huge">x</Text>,
  // @ts-expect-error either the prop or children
  <Text text="x">x</Text>,
  // @ts-expect-error a text has one style: no elements in it
  <Text>before <Text>inside</Text></Text>,
  // @ts-expect-error the handler gets a number
  <Select items={['a']} onSelect={(i: string) => void i} />,
  // @ts-expect-error a first value of the prop's type
  <TextInput defaultText={3} />,
  // @ts-expect-error `default…` is for what the user changes
  <TextInput defaultPlaceholder="x" />,
  // @ts-expect-error its views are props
  <StatusBar><Text>x</Text></StatusBar>,
  // @ts-expect-error no such slot
  <StatusBar middle="x" />,
  // @ts-expect-error a ref is of the component's handle
  <Button label="x" ref={(b: { click(): void } | null) => b?.click()} />,
  // @ts-expect-error a handle is a ref here
  <Button label="x" handle={null} />,
  // @ts-expect-error no such theme
  <ThemeScope theme="windows95" />,
];

run({ title: 'Types', width: 300, updates: 'react' }, <StrictMode><Takes /></StrictMode>).render(null);
// @ts-expect-error a window has a title
run({}, <Takes />);
// @ts-expect-error an element, not a function
run({ title: 'x' }, () => <Takes />);
// @ts-expect-error no such way
run({ title: 'x', updates: 'later' }, <Takes />);
