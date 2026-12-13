// The Aluminium widget gallery in TypeScript: every primitive widget kind in
// one window, plus the responsive layout. A port of examples/gallery-rs as
// far as the TypeScript primitives go, and the app the Node and Bun native
// runs open (packages/aluminium-node/test/native-macos.test.mjs).
//
// What to try: resize the window (below 600 pt the sections stack; the
// switch is a Dyn over useBreakpoint(), and every control keeps its state
// across it), drag the sliders, tick the checkboxes, type and press Enter,
// pick from the drop-down and the radio group, step the quantity, hover
// the glass panel.
//
// Differences from the Rust gallery until the design kit reaches
// TypeScript (WS-8 Phase D): text roles are font sizes and weights, colour
// tokens are system colours, and spacing is in points. The values below are
// the default theme's on macOS (spacing.control 8, related 6, group 20;
// title1 22 pt, title3 15 pt, headline 13 pt bold; radius.large 10), so no
// literal here has a token it should have used instead.
//
// Run natively:            cargo run -p alu -- run examples/gallery.ts
//                          node packages/aluminium-node/bin/alu-node.js run examples/gallery.ts
//                          bun packages/aluminium-bun/bin/alu-bun.js run examples/gallery.ts
// Validate without a GUI:  cargo run -p alu -- run examples/gallery.ts --headless

import {
  signal,
  Column,
  Row,
  Text,
  Button,
  TextInput,
  SecureInput,
  TextArea,
  Checkbox,
  Slider,
  ProgressBar,
  Select,
  Switch,
  RadioGroup,
  NumberInput,
  Divider,
  Image,
  Surface,
  Scroll,
  Spacer,
  FixedSpacer,
  Dyn,
  Show,
  useWindowSize,
  useBreakpoint,
  useAppearance,
  run,
} from 'aluminium';
import type { ImageFit, Signal, StackBuilder } from 'aluminium';

/** The default theme's spacing steps, in points (see the header). */
const SPACE = { xs: 4, related: 6, control: 8, sm: 8, md: 12, lg: 16, group: 20 };
/** The default theme's text roles, as font sizes (see the header). */
const TITLE1 = 22;
const TITLE3 = 15;
const HEADLINE = 13;
const SECONDARY = { system: 'secondaryLabel' } as const;
const ACCENT = { system: 'accent' } as const;

/** A paragraph long enough to demonstrate word wrap at any window width. */
const LONG_TEXT =
  'Labels can opt into word wrap with .wrap(): this paragraph re-flows to fit whatever width the ' +
  'layout gives it, and the row of sections below reflows around it. Native text, native wrapping — ' +
  'the core only computes the frame.';

const FRUITS = ['Apple', 'Banana', 'Cherry', 'Dragonfruit', 'Elderberry'];
const SIZES = ['Small', 'Medium', 'Large'];

/** The committed test image, relative to the workspace root. */
const GRADIENT = 'examples/gallery-rs/assets/gradient.png';

/** A titled section column, shared by the sections below. */
function section(title: string, ...children: Parameters<typeof Column>): StackBuilder {
  return Column(Text(title).fontSize(HEADLINE).bold(), ...children).gap(SPACE.control);
}

/** Extra room between two groups inside one section. */
const breathingRoom = () => FixedSpacer(SPACE.xs);

function textSection() {
  return section(
    'Text',
    Text('Plain label'),
    Text('Title 3 role').fontSize(TITLE3),
    Text('Accent colour').color(ACCENT),
    Text(LONG_TEXT).wrap(),
    Text('Centered within its box').textAlign('center'),
  );
}

function controlsSection(clicks: Signal<number>, level: Signal<number>, agreed: Signal<boolean>) {
  return section(
    'Controls',
    Row(
      Button('Click me')
        .tooltip('Counts your clicks')
        .onClick(() => clicks.update((c) => c + 1)),
      Text(() => `${clicks.get()} clicks`),
    )
      .gap(SPACE.control)
      .align('center'),
    // The checkbox drives the button's enabled() binding; clicking
    // "Continue" un-checks it again, disabling itself.
    Checkbox('I have read the fine print').bind(agreed),
    Button('Continue')
      .enabled(() => agreed.get())
      .onClick(() => agreed.set(false)),
    breathingRoom(),
    Text(() => `Level: ${level.get().toFixed(0)} %`),
    Slider(0, 100).accessibilityLabel('Level').bind(level),
  );
}

function inputSection(name: Signal<string>, submits: Signal<number>) {
  return section(
    'Input',
    TextInput()
      .placeholder('Type your name…')
      .accessibilityLabel('Name')
      .bind(name)
      .onSubmit(() => submits.update((n) => n + 1)),
    Text(() => (name.get() === '' ? 'Hello, stranger.' : `Hello, ${name.get()}!`)),
    Text(() => `Enter pressed ${submits.get()} time(s)`),
    breathingRoom(),
    Button('Clear')
      .onClick(() => name.set(''))
      .enabled(() => name.get() !== ''),
  );
}

function textAreaSection(notes: Signal<string>) {
  return section(
    'Text area',
    TextArea().accessibilityLabel('Notes').bind(notes).height(96),
    Text(() => {
      const t = notes.get();
      // An empty area still shows one (empty) line.
      const lines = Math.max(1, t === '' ? 0 : t.replace(/\n$/, '').split('\n').length);
      return `${[...t].length} chars · ${lines} line(s)`;
    }).color(SECONDARY),
  );
}

function progressSection(progress: Signal<number>, busy: Signal<boolean>) {
  return section(
    'Progress',
    Text(() => `Progress: ${(progress.get() * 100).toFixed(0)} %`),
    Slider(0, 1).accessibilityLabel('Progress').bind(progress),
    ProgressBar()
      .accessibilityLabel('Progress bar')
      .value(() => progress.get())
      .indeterminate(() => busy.get()),
    // While checked the bar shows the platform's marquee animation.
    Checkbox('Indeterminate').bind(busy),
  );
}

function selectSection(fruit: Signal<number>) {
  return section(
    'Select',
    Select(FRUITS).accessibilityLabel('Fruit').bind(fruit),
    Text(() => `Picked: ${FRUITS[fruit.get()] ?? '?'}`),
  );
}

function formSection(advanced: Signal<boolean>, shirt: Signal<number>, qty: Signal<number>) {
  return section(
    'Form controls',
    // A Switch has no label of its own: the settings-row idiom pairs it
    // with a Text pushed apart by a Spacer.
    Row(Text('Advanced options'), Spacer(), Switch().accessibilityLabel('Advanced options').bind(advanced)).align(
      'center',
    ),
    // Flipping the switch on mounts the hint; off destroys it.
    Show(
      () => advanced.get(),
      () => Text('Advanced mode is on.').color(ACCENT),
    ),
    Divider(),
    RadioGroup(SIZES).accessibilityLabel('Size').bind(shirt),
    Text(() => `Size: ${SIZES[shirt.get()] ?? '?'}`),
    Divider(),
    // Fractional step: the arrows move in halves, clamped to 0…10.
    Text(() => `Quantity: ${qty.get()}`),
    NumberInput(0, 10).step(0.5).accessibilityLabel('Quantity').bind(qty),
  );
}

/** One labelled image in a fixed, deliberately non-square 120 × 80 frame. */
function fittedImage(label: string, fit: ImageFit) {
  return Column(
    Image(GRADIENT).fit(fit).accessibilityLabel(`Gradient, ${label}`).width(120).height(80),
    Text(label).color(SECONDARY),
  ).gap(SPACE.related);
}

/**
 * The three fits side by side (about 400 pt), or stacked where that is
 * wider than the room there is: in a compact window, whose scroll viewport
 * can be 280 pt.
 */
function imageSection(stacked = false) {
  const images = [fittedImage('Contain', 'contain'), fittedImage('Cover', 'cover'), fittedImage('Stretch', 'stretch')];
  return section(
    'Image',
    stacked ? Column(...images).gap(SPACE.md) : Row(...images).gap(SPACE.lg).align('start'),
  );
}

function glassSection(
  password: Signal<string>,
  hovered: Signal<boolean>,
  clock: Signal<number>,
  appearance: { get(): 'light' | 'dark' },
) {
  return Surface(
    Text('Glass & appearance').fontSize(HEADLINE).bold(),
    Text(() => `Effective appearance: ${appearance.get() === 'dark' ? 'Dark' : 'Light'}`),
    Text(() => `1-second clock: ${clock.get()}`).fontFamily('mono'),
    SecureInput().placeholder('Secure input').accessibilityLabel('Password').bind(password),
  )
    .material('glass')
    // A faint white veil over the glass, which no system colour describes;
    // the hover fill is the system's selection colour.
    .background(() => (hovered.get() ? { system: 'selectedContentBackground' } : '#FFFFFF18'))
    .borderColor({ system: 'separator' })
    .borderWidth(1)
    .cornerRadius(10)
    .padding(SPACE.md)
    .gap(SPACE.control)
    .onHover((value) => hovered.set(value));
}

run(
  {
    title: 'Aluminium Gallery',
    width: 760,
    height: 560,
    minWidth: 320,
    minHeight: 400,
    titlebarTransparent: true,
    background: 'glass',
    movableByBackground: true,
  },
  () => {
    const size = useWindowSize();
    const bp = useBreakpoint();
    const appearance = useAppearance();

    // Shared state, created once in the window scope, outside the
    // responsive Dyn: switching layouts rebuilds widgets but keeps values.
    const clicks = signal(0);
    const level = signal(35);
    const agreed = signal(false);
    const name = signal('');
    const submits = signal(0);
    const notes = signal('');
    const progress = signal(0.4);
    const busy = signal(false);
    const fruit = signal(0);
    const advanced = signal(false);
    const shirt = signal(0);
    const qty = signal(1);
    const password = signal('');
    const hovered = signal(false);
    const clock = signal(0);
    setInterval(() => clock.set(Math.floor(Date.now() / 1000)), 1000);

    const glass = () => glassSection(password, hovered, clock, appearance);

    return Column(
      // The title bar is transparent and shows no title, so the page's own
      // heading names the window.
      Column(
        Text('Aluminium gallery').fontSize(TITLE1),
        Text(() => {
          const s = size.get();
          const name = bp.get();
          return `${s.width.toFixed(0)} × ${s.height.toFixed(0)} pt · ${name[0].toUpperCase()}${name.slice(1)}`;
        }).color(SECONDARY),
      ).gap(SPACE.related),
      Text('Resize the window: sections sit side by side when there is room and stack vertically below 600 pt.')
        .wrap()
        .color(SECONDARY),
      // The responsive body: the scroll viewport stays put; only the
      // arrangement inside it rebuilds when the breakpoint flips.
      Scroll(
        Dyn(() =>
          bp.get() === 'compact'
            ? Column(
                textSection(),
                controlsSection(clicks, level, agreed),
                inputSection(name, submits),
                textAreaSection(notes),
                progressSection(progress, busy),
                selectSection(fruit),
                formSection(advanced, shirt, qty),
                imageSection(true),
                glass(),
              )
                .gap(SPACE.group)
                .padding([0, SPACE.sm])
            : Column(
                Row(
                  textSection().grow(),
                  controlsSection(clicks, level, agreed).grow(),
                  inputSection(name, submits).grow(),
                )
                  .gap(SPACE.group)
                  .align('start'),
                Row(textAreaSection(notes).grow(), progressSection(progress, busy).grow(), selectSection(fruit).grow())
                  .gap(SPACE.group)
                  .align('start'),
                // The image strip keeps its intrinsic width beside the form in
                // an expanded window; in a medium one the two would not fit
                // side by side, so the strip gets a row of its own.
                bp.get() === 'expanded'
                  ? Row(formSection(advanced, shirt, qty).grow(), imageSection()).gap(SPACE.group).align('start')
                  : Column(formSection(advanced, shirt, qty), imageSection()).gap(SPACE.group),
                glass(),
              )
                .gap(SPACE.group)
                .padding([0, SPACE.sm]),
        ),
      ).grow(),
    )
      .padding(SPACE.group)
      .gap(SPACE.md);
  },
);
