// Color Mixer: an RGB mixer on sliders, in TypeScript. The twin of
// examples/colors-rs.
//
// The three channels are two-way bound to number signals. The colour shown
// is *derived*: rounding and the optional web-safe snap happen in a
// computed(), never by writing back to the sliders. The swatch is a native
// surface whose background follows it. The presets are segments, plus
// "Custom", which is selected whenever the mix matches no preset and brings
// back the last mix you made yourself.
//
// Run natively:            cargo run -p alu -- run examples/colors.ts
// Validate without a GUI:  cargo run -p alu -- run examples/colors.ts --headless

import { batch, computed, run, signal, ui } from '@able.online/aluminium';
import type { HexColor, Signal } from '@able.online/aluminium';

/** Named preset colors, one segment each. */
const PRESETS: [string, number, number, number][] = [
  ['Coral', 255, 127, 80],
  ['Mint', 62, 180, 137],
  ['Sky', 135, 206, 235],
  ['Sun', 255, 196, 0],
  ['Plum', 142, 69, 133],
  ['Slate', 112, 128, 144],
];

/** The segment that stands for the mix the user made. */
const CUSTOM = PRESETS.length;

/**
 * The swatch's width. No token describes a colour sample's size: it is
 * sized to read as a patch of colour beside the form. Its height is the
 * form's.
 */
const SWATCH_WIDTH = 160;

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
  `#${rgb.map((c) => c.toString(16).toUpperCase().padStart(2, '0')).join('')}`;

run({ title: 'Color Mixer', width: 560, height: 360, minWidth: 520, minHeight: 330 }, () => {
  // ---- State ----------------------------------------------------------
  // The sliders own their exact positions; everything shown beside them is
  // derived. The starting values spell a pleasant blue (#3A7BD5), which is
  // also the first custom mix.
  const red = signal(58);
  const green = signal(123);
  const blue = signal(213);
  const custom = signal([58, 123, 213]);
  const webSafe = signal(false);

  // ---- Derived values -------------------------------------------------
  // The web-safe snap happens HERE, in the computed: turn it on and the
  // swatch snaps while the sliders keep their positions; turn it off and
  // the exact mix returns.
  const channels = computed(() => [red, green, blue].map((c) => toChannel(c.get(), webSafe.get())));
  const hex = computed(() => toHex(channels.get()));
  // The preset the sliders spell, or Custom.
  const preset = computed(() => {
    const at = PRESETS.findIndex(([, r, g, b]) => r === red.get() && g === green.get() && b === blue.get());
    return at < 0 ? CUSTOM : at;
  });

  // ---- Actions --------------------------------------------------------
  // Dragging a slider makes the mix the user's own: remember it, so the
  // Custom segment can bring it back after trying a preset.
  const remember = () => custom.set([red.peek(), green.peek(), blue.peek()]);
  // Choosing a segment writes all three channels in one batch, so the
  // sliders, readouts and swatch update in one notification.
  const choose = (index: number) => {
    const [r, g, b] = index === CUSTOM ? custom.peek() : PRESETS[index].slice(1) as number[];
    batch(() => {
      red.set(r);
      green.set(g);
      blue.set(b);
    });
  };

  const channel = (label: string, value: Signal<number>) =>
    ui.Field({ label }, ui.Slider({ min: 0, max: 255, value, onChange: remember, grow: true }));

  return ui.Page({ gap: 'group' },
    // The form and swatch take the page's spare height, so a taller window
    // shows a larger swatch rather than an empty band.
    ui.HStack({ grow: true, gap: 'group', align: 'stretch' },
      ui.VStack({ grow: true },
        ui.Form({},
          channel('Red', red),
          channel('Green', green),
          channel('Blue', blue),
          ui.Field({ label: 'Web safe', help: 'Snaps each channel to a multiple of 51.' }, ui.Switch({ on: webSafe })),
        ),
      ),
      ui.VStack({ width: SWATCH_WIDTH, gap: 'related', align: 'center' },
        ui.Surface({
          role: 'none',
          background: () => hex.get(),
          borderColor: 'separator',
          borderWidth: 'borderWidth',
          cornerRadius: 'radiusLarge',
          a11yLabel: 'Swatch',
          alignSelf: 'stretch',
          grow: true,
        }),
        ui.Text({ text: () => hex.get(), role: 'title2' }),
        ui.Text({ text: () => `rgb(${channels.get().join(', ')})`, color: 'secondaryLabel' }),
      ),
    ),
    // The presets span the page: a segmented control grows along a row, so
    // it sits in one.
    ui.HStack({},
      ui.Segmented({
        items: [...PRESETS.map(([name]) => name), 'Custom'],
        selected: () => preset.get(),
        onSelect: choose,
        a11yLabel: 'Preset',
        grow: true,
      }),
    ),
  );
});
