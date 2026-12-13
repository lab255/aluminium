// Temperature — the classic 7GUIs bidirectional converter, in TypeScript.
// A direct port of examples/temperature-rs: each field is two-way bound to
// its own string signal; editing one converts and writes the OTHER field.
// Conversion runs only in onInput handlers (user edits — programmatic sets
// never re-fire them), so there is no update loop by construction. A Show
// hint names whichever field currently holds unparseable text, and preset
// buttons set both fields consistently inside batch().
//
// Run natively:            cargo run -p alu -- run examples/temperature.ts
// Validate without a GUI:  cargo run -p alu -- run examples/temperature.ts --headless

// Layout values are the default macOS theme's, as the Rust twin gets them
// from tokens (window margin 20, control spacing 8, button spacing 12; text
// roles as point sizes) until the design kit reaches TypeScript (WS-8
// Phase D).

import { signal, batch, Column, Row, Text, Button, TextInput, Show, run } from 'aluminium';

type Field = 'Celsius' | 'Fahrenheit';

// ---- Conversion helpers (plain functions, no UI) --------------------------

const cToF = (c: number) => (c * 9) / 5 + 32;

/** Lenient numeric parse: trims whitespace, rejects empty/NaN/infinite input. */
function parseTemp(text: string): number | null {
  const t = text.trim();
  if (t === '') return null;
  const n = Number(t);
  return Number.isFinite(n) ? n : null;
}

/**
 * Round to 1 decimal for display; drop a trailing ".0" so presets read
 * "100", not "100.0".
 */
function formatTemp(v: number): string {
  const s = v.toFixed(1).replace(/\.0$/, '');
  return s === '-0' ? '0' : s;
}

run({ title: 'Temperature', width: 440, height: 180, minWidth: 320, minHeight: 140 }, () => {
  // ---- State ----------------------------------------------------------
  // Each field owns its text. Deliberately *not* derived from one shared
  // number: 7GUIs semantics keep whatever the user typed, and a failed
  // parse must leave the other field untouched.
  const celsius = signal('');
  const fahrenheit = signal('');
  const invalid = signal<Field | null>(null);

  // One edit handler serves both directions. bind() writes the edited
  // field's signal first, then this runs with the new text: on success we
  // overwrite only the OTHER signal (its input re-renders through the
  // binding), on failure the other field simply keeps its previous value.
  const edit = (field: Field, text: string) => {
    const v = parseTemp(text);
    if (v === null) {
      invalid.set(field);
    } else {
      if (field === 'Celsius') fahrenheit.set(formatTemp(cToF(v)));
      else celsius.set(formatTemp(((v - 32) * 5) / 9));
      invalid.set(null);
    }
  };

  // Presets write both fields (and clear the hint) in one batch, so
  // subscribers see a single consistent update.
  const preset = (c: number) =>
    batch(() => {
      celsius.set(formatTemp(c));
      fahrenheit.set(formatTemp(cToF(c)));
      invalid.set(null);
    });

  return Column(
    // The converter row, straight from the 7GUIs spec.
    Row(
      TextInput()
        .bind(celsius)
        .onInput((text: string) => edit('Celsius', text))
        .grow(),
      Text('Celsius ='),
      TextInput()
        .bind(fahrenheit)
        .onInput((text: string) => edit('Fahrenheit', text))
        .grow(),
      Text('Fahrenheit'),
    )
      .gap(8)
      .align('center'),

    // Presets: 98.6 °F is body temperature (37 °C); −40 is where the
    // scales cross.
    Row(
      Button('0 °C').onClick(() => preset(0)),
      Button('100 °C').onClick(() => preset(100)),
      Button('98.6 °F').onClick(() => preset(37)),
      Button('-40°').onClick(() => preset(-40)),
    ).gap(12),

    // The hint mounts only while a field is unparseable and names it.
    Show(
      () => invalid.get() !== null,
      () =>
        Text(() => {
          const f = invalid.get();
          if (f === null) return '';
          const other = f === 'Celsius' ? 'Fahrenheit' : 'Celsius';
          return `${f} doesn't parse as a number — ${other} keeps its last value.`;
        })
          // The warning colour (no system colour names it in TypeScript yet).
          .color('#b26c00')
          .wrap(),
    ),
  )
    .padding(20)
    .gap(8);
});
