// Temperature: the classic 7GUIs bidirectional converter, in TypeScript.
// The twin of examples/temperature-rs.
//
// Each field is two-way bound to its own string signal (`text: celsius`);
// `onInput` converts and writes the OTHER field. It runs for the user's
// edits, never for a signal's writes, so there is no update loop by
// construction. While one field holds unparseable text, its `error` says
// so under it, and to assistive technology. The presets set both fields
// inside batch().
//
// Run natively:            cargo run -p alu -- run examples/temperature.ts
// Validate without a GUI:  cargo run -p alu -- run examples/temperature.ts --headless

import { batch, run, signal, ui } from '@able.online/aluminium';

type Scale = 'Celsius' | 'Fahrenheit';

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

run({ title: 'Temperature', width: 440, height: 220, minWidth: 440, minHeight: 200 }, () => {
  // ---- State ----------------------------------------------------------
  // Each field owns its text. Deliberately *not* derived from one shared
  // number: 7GUIs semantics keep whatever the user typed, and a failed
  // parse must leave the other field untouched.
  const celsius = signal('');
  const fahrenheit = signal('');
  const invalid = signal<Scale | null>(null);

  // The edited field's signal is written first, then this runs with the new
  // text: on success it overwrites only the OTHER signal, on failure the
  // other field keeps its previous value.
  const edit = (scale: Scale, text: string) => {
    const v = parseTemp(text);
    if (v === null) {
      // An empty field is not an error: it is waiting for input.
      invalid.set(text.trim() === '' ? null : scale);
      return;
    }
    if (scale === 'Celsius') fahrenheit.set(formatTemp(cToF(v)));
    else celsius.set(formatTemp(((v - 32) * 5) / 9));
    invalid.set(null);
  };

  // Presets write both fields (and clear the error) in one batch, so
  // subscribers see a single consistent update.
  const preset = (label: string, c: number) =>
    ui.Button({
      label,
      onInvoke: () =>
        batch(() => {
          celsius.set(formatTemp(c));
          fahrenheit.set(formatTemp(cToF(c)));
          invalid.set(null);
        }),
    });

  const field = (scale: Scale, text: typeof celsius, placeholder: string) =>
    ui.Field(
      {
        label: scale,
        error: () => {
          const other = scale === 'Celsius' ? 'Fahrenheit' : 'Celsius';
          return invalid.get() === scale ? `Not a number. ${other} keeps its last value.` : null;
        },
      },
      ui.TextInput({ text, placeholder, onInput: (t) => edit(scale, t) }),
    );

  return ui.Page({ gap: 'group' },
    // The fields share a label column, on their labels' baselines.
    ui.Form({ style: 'columns' },
      field('Celsius', celsius, '°C'),
      field('Fahrenheit', fahrenheit, '°F'),
    ),
    // 98.6 °F is body temperature (37 °C); −40 is where the scales cross.
    ui.HStack({ gap: 'button', justify: 'end' },
      preset('0 °C', 0),
      preset('100 °C', 100),
      preset('98.6 °F', 37),
      preset('−40°', -40),
    ),
  );
});
