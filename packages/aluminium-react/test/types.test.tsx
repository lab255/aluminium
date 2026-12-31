// What the types take and what they refuse. Each `@ts-expect-error` has to be one.
import { StrictMode, useRef, useState, type ReactNode } from 'react';
import {
  Button, Checkbox, createPortal, DatePicker, Dialog, Field, flushSync, Form, LogView, NavigationSplit, Page, run, Section, Select, signal, Slider,
  StatusBar, Tabs, Text, TextInput, ThemeScope, useBreakpoint, useSignal, useWindow, useWindowSize, VStack, WebView, type Handle,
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
      <Dialog title="Sure?" actions={[{ title: 'Yes' }]} onClose={(action: number | null) => void action}>text</Dialog>
      <VStack gap="group">{children}{null}{false}{text && <Text>{text}</Text>}{[1, 2].map((i) => <Text key={i}>{i}</Text>)}</VStack>
      {field.current && createPortal(<Text>there</Text>, { in: field.current, slot: 'content' })}
      <LogView ref={(handle) => handle?.append('line')} />
      <WebView url="app://index.html" ref={(handle) => handle?.reload()} />
    </Page>
  );
}

export const refused = [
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
