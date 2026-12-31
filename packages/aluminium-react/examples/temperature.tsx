// Temperature, a form in React: the twin of examples/temperature.ts. The two
// show the same widgets.
//
// Both fields are controlled: each shows the text that the state has for it,
// and what the user types into one gives the other its text. Text that is no
// number stays where it was typed, with an error under it, and leaves the
// other field as it was.
//
// On Bun:   bun ../aluminium-bun/bin/alu-bun.js run examples/temperature.tsx
// On Node:  npm run build:examples
//           node ../aluminium-node/bin/alu-node.js run dist/temperature.js
// Without a window: the same, with --headless.

import { useState } from 'react';
import { Button, Field, Form, HStack, Page, run, TextInput } from '@able.online/aluminium-react';

type Scale = 'Celsius' | 'Fahrenheit';
const other = (scale: Scale): Scale => (scale === 'Celsius' ? 'Fahrenheit' : 'Celsius');

const toFahrenheit = (c: number) => (c * 9) / 5 + 32;
const toCelsius = (f: number) => ((f - 32) * 5) / 9;

/** The number that `text` says, or null. */
function parse(text: string): number | null {
  const n = Number(text.trim() || NaN);
  return Number.isFinite(n) ? n : null;
}

/** One decimal at most: "100", not "100.0". */
function format(value: number): string {
  const text = value.toFixed(1).replace(/\.0$/, '');
  return text === '-0' ? '0' : text;
}

const PRESETS = [['0 °C', 0], ['100 °C', 100], ['98.6 °F', 37], ['−40°', -40]] as const;

function Temperature() {
  const [texts, setTexts] = useState({ Celsius: '', Fahrenheit: '' });
  const [invalid, setInvalid] = useState<Scale | null>(null);

  const edit = (scale: Scale, text: string) => {
    const value = parse(text);
    // An empty field is no error: it waits for input.
    setInvalid(value === null && text.trim() !== '' ? scale : null);
    setTexts((now) => ({
      ...now,
      [scale]: text,
      ...(value !== null && { [other(scale)]: format(scale === 'Celsius' ? toFahrenheit(value) : toCelsius(value)) }),
    }));
  };
  const preset = (celsius: number) => {
    setInvalid(null);
    setTexts({ Celsius: format(celsius), Fahrenheit: format(toFahrenheit(celsius)) });
  };

  const field = (scale: Scale, placeholder: string) => (
    <Field label={scale} error={invalid === scale ? `Not a number. ${other(scale)} keeps its last value.` : null}>
      <TextInput text={texts[scale]} placeholder={placeholder} onInput={(text) => edit(scale, text)} />
    </Field>
  );

  return (
    <Page gap="group">
      <Form style="columns">
        {field('Celsius', '°C')}
        {field('Fahrenheit', '°F')}
      </Form>
      <HStack gap="button" justify="end">
        {PRESETS.map(([label, celsius]) => (
          <Button key={label} label={label} onInvoke={() => preset(celsius)} />
        ))}
      </HStack>
    </Page>
  );
}

run({ title: 'Temperature', width: 440, height: 220, minWidth: 440, minHeight: 200 }, <Temperature />);
