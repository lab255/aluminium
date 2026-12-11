// Color Mixer — an RGB mixer on sliders, in TypeScript. A direct port of
// examples/colors-rs: two-way slider bindings, a computed() that derives the
// hex color (with an optional web-safe snap — derived state, never written
// back to the sliders), a Dyn-rebuilt swatch, and preset buttons that set
// all three channels inside batch().
//
// Run natively:            cargo run -p alu -- run examples/colors.ts
// Validate without a GUI:  cargo run -p alu -- run examples/colors.ts --headless

import {
  signal,
  computed,
  batch,
  Column,
  Row,
  Text,
  Button,
  Checkbox,
  Slider,
  Spacer,
  Dyn,
  run,
} from 'aluminium';
import type { HexColor, Signal } from 'aluminium';

/** Named preset colors for the one-click swatch buttons. */
const PRESETS: [string, number, number, number][] = [
  ['Coral', 255, 127, 80],
  ['Mint', 62, 180, 137],
  ['Sky', 135, 206, 235],
  ['Sun', 255, 196, 0],
  ['Plum', 142, 69, 133],
  ['Slate', 112, 128, 144],
];

/**
 * Round a raw slider position to a displayable channel, optionally snapped
 * to the web-safe palette (multiples of 51). Plain math, out of the view code.
 */
const toChannel = (raw: number, webSafe: boolean): number => {
  const c = Math.min(255, Math.max(0, Math.round(raw)));
  return webSafe ? Math.round(c / 51) * 51 : c;
};

/** `[r, g, b]` → `'#RRGGBB'`. */
const toHex = (rgb: number[]): HexColor =>
  `#${rgb.map((c: number) => c.toString(16).toUpperCase().padStart(2, '0')).join('')}`;

// The swatch body: a few lines of full-block glyphs. Block characters render
// in the label's text color, so coloring the label paints a patch.
const SWATCH = Array(4).fill('█'.repeat(18)).join('\n');

run({ title: 'Color Mixer', width: 460, height: 400, minWidth: 360, minHeight: 320 }, () => {
  // ---- State ----------------------------------------------------------
  // The sliders own their exact positions; everything shown below them is
  // derived. The starting values spell a pleasant blue (#3A7BD5).
  const red = signal(58);
  const green = signal(123);
  const blue = signal(213);
  const webSafe = signal(false);

  // ---- Derived values -------------------------------------------------
  // The web-safe snap happens HERE, in the computed, not by writing back to
  // the channel signals: check the box and the swatch snaps while the
  // sliders keep their positions; uncheck and the exact mix returns.
  const channels = computed(() => {
    const snap = webSafe.get();
    return [toChannel(red.get(), snap), toChannel(green.get(), snap), toChannel(blue.get(), snap)];
  });
  const hex = computed(() => toHex(channels.get()));

  // One channel row: bold letter, slider bound to the raw signal, and a
  // fixed-width live value so the row doesn't jitter as digits change.
  const channelRow = (label: string, chan: Signal<number>) =>
    Row(
      Text(label).bold().width(16),
      Slider(0, 255).bind(chan).grow(),
      Text(() => String(Math.round(chan.get()))).width(34).textAlign('end'),
    )
      .gap(10)
      .align('center');

  return Column(
    channelRow('R', red),
    channelRow('G', green),
    channelRow('B', blue),

    // The swatch. .color() is a creation-time prop, so the block text sits
    // in a Dyn and is rebuilt whenever the mixed color changes; the two
    // labels under it only change their text, so reactive closures suffice.
    Column(
      Dyn(() => Text(SWATCH).color(hex.get()).textAlign('center')),
      Text(() => hex.get()).fontSize(22).bold(),
      Text(() => {
        const [r, g, b] = channels.get();
        return `rgb(${r}, ${g}, ${b})`;
      }).color('#828282'),
    )
      .gap(2)
      .align('center'),

    Spacer(),

    // Presets: each button writes all three channels inside batch(), so
    // sliders, value labels, and swatch update in one notification.
    Row(
      ...PRESETS.map(([name, r, g, b]) =>
        Button(name).onClick(() =>
          batch(() => {
            red.set(r);
            green.set(g);
            blue.set(b);
          }),
        ),
      ),
    )
      .gap(8)
      .justify('center'),

    Row(
      Checkbox('Web safe').bind(webSafe),
      Text('snaps the mix to multiples of 51').color('#828282'),
    )
      .gap(8)
      .align('center'),
  )
    .padding(16)
    .gap(10);
});
