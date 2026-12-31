// The Aluminium gallery: the twin of examples/gallery-rs, every component in
// every state. A sidebar of nine pages; the window's toolbar has the
// appearance commands and a search field that filters the sidebar. The View
// menu swaps pages: the pickers and the color pickers for Controls, a
// terminal for Text, form rows for Forms, tables for Lists.
//
// Everything is drawn in the platform's own design. Only the Design kit page
// and the Design choices show kits, each inside a `ThemeScope`.
//
// What the Rust gallery does and TypeScript cannot yet (docs/TYPESCRIPT.md,
// "Gaps"): read the theme's values (the legend of the metrics overlay names
// its bands without their size, and the state matrices take the page's margin
// to be 20 points) and a pane's width (they take the sidebar's to be its
// first), show a popover with the app's own content (a dialog stands in),
// scroll a field into view when it is focused, and give a picker or a cell grid
// a test id.
//
// The sample data is fixed, so that every run shows the same.
//
// Run natively:            cargo run -p alu -- run examples/gallery.ts
// Validate without a GUI:  cargo run -p alu -- run examples/gallery.ts --headless

import {
  Column, computed, cellStyle, cellWidth, designKit, Dyn, effect, invokeCommand, openFileDialog, Row, run,
  saveFileDialog, Show, showAlert, showDialog, showToast, signal, Spacer, TextArea, ThemeScope, ui, useBreakpoint,
  useWindow, useWindowSize,
} from '@able.online/aluminium';
import type {
  AnsiColorName, CellFrame, CellStyle, CellStyleOptions, ChosenPath, Signal, Theme, ThemeColor, View,
} from '@able.online/aluminium';

// --- Pages -------------------------------------------------------------------

const PAGES = [
  { id: 'controls', title: 'Controls', icon: 'settings', section: 'Components' },
  { id: 'text', title: 'Text', icon: 'document', section: 'Components' },
  { id: 'forms', title: 'Forms', icon: 'edit', section: 'Components' },
  { id: 'lists', title: 'Lists', icon: 'list', section: 'Components' },
  { id: 'dialogs', title: 'Dialogs', icon: 'info', section: 'Components' },
  { id: 'navigation', title: 'Navigation', icon: 'sidebar', section: 'Components' },
  { id: 'feedback', title: 'Feedback', icon: 'bell', section: 'Components' },
  { id: 'layout', title: 'Layout', icon: 'grid', section: 'System' },
  { id: 'kit', title: 'Design kit', icon: 'star', section: 'System' },
] as const;
type PageId = (typeof PAGES)[number]['id'];

const APPEARANCES = [
  { id: 'system', title: 'Automatic', icon: 'fullscreen' },
  { id: 'light', title: 'Light', icon: 'sun' },
  { id: 'dark', title: 'Dark', icon: 'moon' },
] as const;

/** The built-in kits, by name. */
const KITS: [name: string, theme: Theme][] = [
  ['Aluminium', 'aluminium'],
  ['Graphite', designKit({
    name: 'Graphite',
    accent: '#1F9E8F',
    neutral: { hue: 250, chroma: 0.004, contrast: 0.8 },
    radius: { style: 'rounded', base: 3 },
    density: 'compact',
    typeScale: { base: 12, ratio: 1.15, regular: 400, emphasis: 600 },
    controlHeight: 26,
    elevation: 'flat',
    stroke: { width: 1, contrast: 0.8 },
    focusRing: { width: 2, offset: 0 },
  })],
  ['Sorbet', designKit({
    name: 'Sorbet',
    accent: '#E8590C',
    neutral: { hue: 55, chroma: 0.015, contrast: 0.4 },
    radius: { style: 'pill', base: 12 },
    density: 'comfortable',
    typeScale: { base: 15, ratio: 1.25, regular: 400, emphasis: 700 },
    controlHeight: 34,
    elevation: 'shadow',
    stroke: { width: 1, contrast: 0.3 },
    focusRing: { width: 3, offset: 2 },
  })],
  ['Paper', designKit({
    name: 'Paper',
    accent: '#B3261E',
    neutral: { hue: 85, chroma: 0.012, contrast: 1 },
    radius: { style: 'sharp' },
    density: 'regular',
    typeScale: { base: 14, ratio: 1.333, regular: 400, emphasis: 700 },
    controlHeight: 30,
    elevation: 'tinted',
    stroke: { width: 1, contrast: 1 },
    focusRing: { width: 2, offset: 2 },
  })],
];

// --- State -------------------------------------------------------------------
//
// Every signal is made once, here, so that a page built again (another one
// was shown, or the window crossed a breakpoint) keeps its values.

const selection = signal<PageId | null>('controls');
/** The toolbar's search text, which filters the sidebar. */
const filter = signal('');
const appearance = signal<(typeof APPEARANCES)[number]['id']>('system');
/** The metrics overlay of the Layout page. */
const overlay = signal(false);
const formRows = signal(false);
const showPickers = signal(false);
const showColors = signal(false);
const showTerminal = signal(false);
const showTables = signal(false);
/** Whether the lists build only the rows in view, for comparing the two ways. */
const visibleRows = signal(false);
/** What the last sample command did. */
const lastCommand = signal('');

const times = <T>(count: number, make: (i: number) => T): T[] => Array.from({ length: count }, (_, i) => make(i));

/** One signal for each matrix cell with a value, so that every cell is live on its own. */
const controlsState = () => ({
  toggles: times(16, (i) => signal(i % 8 >= 4)),
  choices: times(12, () => signal(0)),
  values: times(8, (i) => signal(i < 4 ? 0.4 : 1)),
  texts: times(17, (i) => signal(['', 'hunter2', '', 'A few lines of notes.', ''][Math.floor(i / 4)]!)),
});
type ControlsState = ReturnType<typeof controlsState>;
const controls = controlsState();
/** The Design kit page's: the platform's, then each kit's. */
const kitControls = times(1 + KITS.length, controlsState);

// --- Shared pieces -----------------------------------------------------------

type Child = View | null | undefined | false;

/** A titled example whose content has a surface of its own. */
const specimen = (title: string, content: View) =>
  ui.VStack({ gap: 'sectionHeader' }, ui.Text({ text: title, wrap: true, role: 'headline' }), content);

/** Secondary text: a caption under an example. */
const note = (text: string) => ui.Text({ text, wrap: true, role: 'footnote', color: 'secondaryLabel' });

/** A live result beside a button. */
const result = (text: Signal<string>, testId: string) => ui.Text({ text, color: 'secondaryLabel', testId });

/** A button that opens something, and the result beside it. */
const trigger = (...views: View[]) => ui.HStack({ gap: 'control' }, ...views);

/** A frame for what has no height of its own on a page that scrolls. */
const framed = (view: View, height = 220) => Column(view).height(height).minHeight(height);

/** Two examples side by side where the window has room, else one above the other. */
function pair(left: () => View, right: () => View): View {
  const breakpoint = useBreakpoint();
  return Dyn(() =>
    breakpoint.get() === 'compact'
      ? ui.VStack({ gap: 'group' }, left(), right())
      : ui.HStack({ gap: 'group', align: 'start' }, Column(left()).grow(), Column(right()).grow()));
}

/** {@link pair} in equal halves, whatever the text in each. */
function halves(left: () => View, right: () => View): View {
  const breakpoint = useBreakpoint();
  return Dyn(() =>
    ui.Grid({ gap: 'group', columns: breakpoint.get() === 'compact' ? ['fill'] : ['fill', 'fill'] }, left(), right()));
}

/** A choice of design above `samples`, which are drawn in it. */
function inDesigns(testId: string, design: Signal<number>, samples: () => View, ...fields: View[]): View[] {
  return [
    ui.Form({ style: 'grouped' }, ui.Section({},
      ui.Field({ label: 'Design' },
        ui.Select({ items: ['Platform', ...KITS.map(([name]) => name)], selected: design, testId })),
      ...fields)),
    Dyn(() => {
      const kit = KITS[design.get() - 1];
      return kit ? ThemeScope({ theme: kit[1] }, samples()) : samples();
    }),
  ];
}

const STATES = ['Rest', 'Focused', 'Disabled', 'Small'];
const sizeOf = (state: number) => (STATES[state] === 'Small' ? 'small' : 'regular');
/** Of the states, how many fit side by side: all, two or one. */
const PER_ROW = [4, 2, 1];
/** The width of a matrix beside its state columns, and the least of one of those. */
const MATRIX_LEADING = 110;
/**
 * The columns of labels, in ems of the body text: a matrix's variants and the
 * metrics form's fields. Each group is a grid of its own, so what they share
 * is this width.
 */
const VARIANT_NAME = 7.5;
const FIELD_NAME = 3.5;
/** The size of the body text in the Mac theme, and in each of {@link KITS}. */
const BODY = 13;
const KIT_BODIES = [14, 12, 15, 14];
const STATE_COLUMN = 118;
/** The sidebar with its divider, and the page's margin. */
const SIDEBAR = 221;
const MARGIN = 20;

/** What a matrix cell's control gets: its state, its names, and a full column where it asks. */
interface CellProps {
  enabled: boolean;
  a11yLabel: string;
  testId: string;
}

/**
 * The states as columns and the variants as rows. The cells of a variant
 * that `fills` take the column's width, the others their own. Where the
 * window has no room for all the states, a second block has the rest.
 */
function matrix(
  page: string,
  variants: readonly string[],
  fills: (variant: number) => boolean,
  cell: (variant: number, state: number, props: CellProps) => Child,
  name = (variant: string) => variant,
  body = BODY,
): View {
  const size = useWindowSize();
  const perRow = computed(() => {
    const { width } = size.get();
    const pane = width < 600 ? width : width - SIDEBAR;
    const fit = Math.floor((pane - 2 * MARGIN - MATRIX_LEADING) / STATE_COLUMN);
    return PER_ROW.find((n) => n <= fit) ?? 1;
  });
  const slug = (s: string) => s.toLowerCase().replaceAll(' ', '-');
  const empty = () => ui.Text({ text: '' });
  return Dyn(() => {
    const count = perRow.get();
    const cells: View[] = [];
    for (let first = 0; first < STATES.length; first += count) {
      const states = STATES.slice(first, first + count);
      cells.push(ui.Text({ text: '', minWidth: body * VARIANT_NAME }));
      for (const state of states) {
        // One control has the focus at a time: the page's note says so.
        const text = state === 'Focused' ? 'Focused*' : state;
        cells.push(ui.Text({ text, truncation: 'end', role: 'caption', color: 'secondaryLabel' }));
      }
      variants.forEach((variant, v) => {
        cells.push(ui.Text({ text: variant, wrap: true, color: 'secondaryLabel' }));
        states.forEach((state, i) => {
          const view = cell(v, first + i, {
            enabled: state !== 'Disabled',
            a11yLabel: `${name(variant)}, ${state}`,
            testId: `${page}.${slug(name(variant))}.${slug(state)}`,
          });
          const sized = view ? ui.ControlSizeScope({ controlSize: sizeOf(first + i) }, view) : empty();
          // A cell fills its column; in a row, a control keeps its width.
          cells.push(fills(v) ? sized : Row(sized));
        });
      });
    }
    const columns = ['fit', ...times(count, () => 'fill')];
    return ui.Grid({ columns, rowGap: 'control', columnGap: 'control', align: 'center' }, ...cells);
  });
}

/** The width of a control that fills its column. */
const WHOLE = { width: '100%', minWidth: 0 } as const;

// --- Controls ----------------------------------------------------------------

const buttonGroup = (page: string, body?: number) => ui.Group({ title: 'Buttons' },
  matrix(
    page,
    ['Bordered', 'Prominent', 'Plain', 'Destructive'],
    () => false,
    (v, s, { a11yLabel, ...props }) => ui.Button({
      ...props,
      controlSize: sizeOf(s),
      label: v === 3 ? 'Delete' : 'Button',
      buttonStyle: (['bordered', 'prominent', 'plain', 'bordered'] as const)[v],
      role: v === 3 ? 'destructive' : 'normal',
      a11yLabel: a11yLabel.replace(/^button (.*),/, '$1 button,'),
    }),
    (variant) => `button ${variant}`,
    body,
  ));

const toggleGroup = (page: string, state: ControlsState, body?: number) => ui.Group({ title: 'Toggles' },
  matrix(
    page,
    ['Checkbox off', 'Checkbox on', 'Switch off', 'Switch on', 'Radio'],
    () => false,
    (v, s, props) => {
      const on = state.toggles[v * 4 + s]!;
      if (v < 2) return ui.Checkbox({ ...props, label: v === 0 ? 'Off' : 'On', checked: on });
      if (v < 4) return ui.Switch({ ...props, on });
      return ui.RadioGroup({ ...props, items: ['One', 'Two', 'Three'], selected: state.choices[s] });
    },
    undefined,
    body,
  ));

const selectionGroup = (page: string, state: ControlsState) => ui.Group({ title: 'Selection and range' },
  matrix(page, ['Select', 'Segmented', 'Slider', 'Number', 'Progress'], (v) => v >= 2, (v, s, props) => {
    switch (v) {
      case 0: return ui.Select({ ...props, items: ['Apple', 'Banana', 'Cherry'], selected: state.choices[4 + s] });
      case 1:
        return ui.Segmented({
          ...props, controlSize: sizeOf(s), items: ['A', 'B', 'C'], selected: state.choices[8 + s],
        });
      case 2: return ui.Slider({ ...props, ...WHOLE, min: 0, max: 1, value: state.values[s] });
      case 3: return ui.NumberInput({ ...props, ...WHOLE, min: 0, max: 10, value: state.values[4 + s] });
    }
    // A progress bar is never focused or disabled: one shows its value, the
    // small one only that something goes on.
    const { enabled, ...rest } = props;
    if (s !== 0 && s !== 3) return null;
    return ui.ProgressBar({ ...rest, ...WHOLE, ...(s === 0 ? { value: 0.6 } : { indeterminate: true }) });
  }));

const entryGroup = (page: string, state: ControlsState) => ui.Group({ title: 'Text entry' },
  matrix(page, ['Text field', 'Secure field', 'Search field', 'Text area'], () => true, (v, s, props) => {
    const text = state.texts[v * 4 + s]!;
    switch (v) {
      case 0: return ui.TextInput({ ...props, ...WHOLE, text, placeholder: 'Name' });
      case 1: return ui.SecureInput({ ...props, ...WHOLE, text, placeholder: 'Password' });
      case 2: return Row(ui.SearchField({ ...props, text, placeholder: 'Find', grow: true })).width('100%').minWidth(0);
    }
    return TextArea()
      .bind(text)
      .enabled(() => props.enabled)
      .accessibilityLabel(props.a11yLabel)
      .testId(props.testId)
      .width('100%')
      .minWidth(0);
  }),
  // The error state: a form shows it under the field.
  ui.Form({ style: 'columns' }, ui.Section({},
    ui.Field({ label: 'Error', required: true, error: 'Enter a name.' },
      ui.TextInput({ text: state.texts[16], placeholder: 'Name', testId: `${page}.text-field.error` })))));

const controlsPage = () => [
  buttonGroup('controls'),
  toggleGroup('controls', controls),
  selectionGroup('controls', controls),
  entryGroup('controls', controls),
  note('* Only one control can have keyboard focus at a time, so the Focused column looks like Rest here; '
    + 'each family is captured focused in a scene of its own (controls-focus-buttons, controls-focus-text).'),
];

// --- Text --------------------------------------------------------------------

const ROLES = [
  ['largeTitle', 'Large Title'], ['title1', 'Title 1'], ['title2', 'Title 2'], ['title3', 'Title 3'],
  ['headline', 'Headline'], ['body', 'Body'], ['callout', 'Callout'], ['footnote', 'Footnote'], ['caption', 'Caption'],
] as const;
const COLOURS: [ThemeColor, string][] = [
  ['label', 'Label'], ['secondaryLabel', 'Secondary label'], ['tertiaryLabel', 'Tertiary label'],
  ['accentText', 'Accent text'], ['link', 'Link'], ['info', 'Information'], ['success', 'Success'],
  ['warning', 'Warning'], ['danger', 'Danger'],
];

const textPage = () => [
  ui.Group({ title: 'Type ramp' }, ...ROLES.map(([role, text]) => ui.Text({ text, role, wrap: true }))),
  ui.Group({ title: 'Colour roles' }, ...COLOURS.map(([color, text]) => ui.Text({ text, color, wrap: true }))),
  ui.Group({ title: 'Wrapping and truncation' },
    ui.Text({
      text: 'Text wraps to the width its container gives it. This paragraph re-flows when the window is resized, '
        + 'and keeps the line height its text role sets.',
      wrap: true,
    }),
    ui.Text({
      text: 'A single line that truncates at its end when the window is too narrow to show all of it, '
        + 'rather than wrapping.',
      truncation: 'end',
    })),
  ui.Group({ title: 'Selectable text' },
    ui.Text({ text: 'This text can be selected and copied: ID 7F3A-21C9.', wrap: true, selectable: true })),
];

// --- Terminal ----------------------------------------------------------------

// A recorded session, replayed: no shell is started. A `frame` holds edits
// that are one update; `text <style>|<text>|` writes at the cursor, `nl` goes
// to the next row and `title` names the session. A style is a list of
// `fg=<colour>`, `bg=<colour>`, bold, dim, italic, underline, double, curly,
// strike and inverse. The same as examples/gallery-rs/assets/terminal-session.txt.
const SESSION = `
frame
title gallery — zsh
text fg=green,bold|gallery|
text |:|
text fg=blue,bold|~|
text |$ palette|
nl
frame
text fg=black|black|
text | |
text fg=red|red|
text | |
text fg=green|green|
text | |
text fg=yellow|yellow|
text | |
text fg=blue|blue|
text | |
text fg=magenta|magenta|
text | |
text fg=cyan|cyan|
text | |
text fg=white|white|
nl
text fg=bright-black|black|
text | |
text fg=bright-red|red|
text | |
text fg=bright-green|green|
text | |
text fg=bright-yellow|yellow|
text | |
text fg=bright-blue|blue|
text | |
text fg=bright-magenta|magenta|
text | |
text fg=bright-cyan|cyan|
text | |
text fg=bright-white|white|
nl
text bg=black|  |
text bg=red|  |
text bg=green|  |
text bg=yellow|  |
text bg=blue|  |
text bg=magenta|  |
text bg=cyan|  |
text bg=white|  |
text bg=bright-black|  |
text bg=bright-red|  |
text bg=bright-green|  |
text bg=bright-yellow|  |
text bg=bright-blue|  |
text bg=bright-magenta|  |
text bg=bright-cyan|  |
text bg=bright-white|  |
nl
frame
text fg=green,bold|gallery|
text |:|
text fg=blue,bold|~|
text |$ styles|
nl
text bold|bold|
text | |
text dim|dim|
text | |
text italic|italic|
text | |
text underline|underline|
text | |
text double|double|
text | |
text curly|curly|
text | |
text strike|strike|
text | |
text inverse|inverse|
nl
frame
text fg=green,bold|gallery|
text |:|
text fg=blue,bold|~|
text |$ ls -l|
nl
text |┌────────────┬────────┬────────┐|
nl
text |│ |
text bold|Name      |
text | │ |
text bold|Size  |
text | │ |
text bold|Kind  |
text | │|
nl
text |├────────────┼────────┼────────┤|
nl
text |│ |
text fg=blue|notes.md  |
text | │ 4 KB   │ text   │|
nl
text |│ |
text fg=blue|日本語.txt|
text | │ 2 KB   │ text   │|
nl
text |│ |
text fg=green,bold|build.sh  |
text | │ 1 KB   │ script │|
nl
text |└────────────┴────────┴────────┘|
nl
frame
text fg=green,bold|gallery|
text |:|
text fg=blue,bold|~|
text |$ |
`;
const COLUMNS = 72;
const ROWS = 20;

type Recorded = { text: string; style: CellStyle } | { title: string } | 'nl';

function sessionStyle(spec: string): CellStyle {
  const style: CellStyleOptions = {};
  const colour = (name: string) => name.replace(/-(.)/, (_, c: string) => c.toUpperCase()) as AnsiColorName;
  for (const part of spec.split(',')) {
    if (part.startsWith('fg=')) style.foreground = colour(part.slice(3));
    else if (part.startsWith('bg=')) style.background = colour(part.slice(3));
    else if (part === 'underline') style.underline = 'single';
    else if (part === 'double' || part === 'curly') style.underline = part;
    else if (part === 'strike') style.strikethrough = true;
    else if (part) style[part as 'bold' | 'dim' | 'italic' | 'inverse'] = true;
  }
  return cellStyle(style);
}

const FRAMES: Recorded[][] = SESSION.trim().split(/^frame\n/m).slice(1).map((frame) =>
  frame.split('\n').filter(Boolean).map((line): Recorded => {
    if (line === 'nl') return 'nl';
    if (line.startsWith('title ')) return { title: line.slice(6) };
    const [, style, text] = /^text ([^|]*)\|(.*)\|$/.exec(line)!;
    return { text: text!, style: sessionStyle(style!) };
  }));

function terminal(): View {
  const handle = ui.CellGrid.handle();
  let [row, column] = [0, 0];
  const replay = (f: CellFrame, frame: Recorded[]) => {
    for (const command of frame) {
      if (command === 'nl') {
        column = 0;
        if (row + 1 < ROWS) row += 1;
        else f.scroll(0, ROWS, 1);
      } else if ('title' in command) {
        f.title(command.title);
      } else {
        f.put(row, column, command.text, command.style);
        for (const c of command.text) column = Math.min(column + cellWidth(c), COLUMNS);
      }
    }
    f.cursor({ row, column });
  };
  handle.update((f) => FRAMES.forEach((frame) => replay(f, frame)));
  return ui.CellGrid({
    handle,
    label: 'Recorded session',
    columns: COLUMNS,
    rows: ROWS,
    // What is typed is echoed, and Return starts a new prompt.
    onInput: (input) => {
      if (input.type === 'text') handle.update((f) => replay(f, [{ text: input.text, style: cellStyle() }]));
      else if (input.type === 'key' && input.key === 'Enter') {
        handle.update((f) => replay(f, ['nl', ...FRAMES[FRAMES.length - 1]!]));
      }
    },
  });
}

const terminalDesign = signal(0);
const terminalPage = () => inDesigns('terminal.design', terminalDesign, terminal);

// --- Forms -------------------------------------------------------------------

const form = {
  name: signal('Ada Lovelace'),
  size: signal(1),
  login: signal(true),
  mobile: signal(false),
  columnName: signal('Ada'),
  columnEmail: signal('ada@example.com'),
  columnWebsite: signal('https://example.com'),
  news: signal(false),
  stackedName: signal('Ada'),
  stackedEmail: signal('ada@example.com'),
  email: signal(''),
  alerts: signal(false),
  opened: signal('Not opened yet'),
};

const textField = (label: string, text: Signal<string>) => ui.Field({ label }, ui.TextInput({ text }));

const formsPage = () => [
  ui.Form({ style: 'grouped' }, ui.Section({ title: 'Grouped' },
    ui.Field({ label: 'Name' }, ui.TextInput({ text: form.name, testId: 'forms.name.rest' })),
    ui.Field({ label: 'Text size' }, ui.Select({ items: ['Small', 'Medium', 'Large'], selected: form.size })),
    ui.Field({ label: 'Open at login', help: 'Start in the background when you sign in.' },
      ui.Switch({ on: form.login })),
    ui.Field({ label: 'Sync over mobile data', help: 'Needs a signed-in account.' },
      ui.Switch({ on: form.mobile, enabled: false, testId: 'forms.mobile.disabled' })))),
  ui.Form({ style: 'grouped' }, ui.Section({ title: 'Validation', footer: 'The address is checked as you type.' },
    ui.Field({
      label: 'Email',
      required: true,
      error: () => (/^$|^[^@]+@./.test(form.email.get()) ? null : 'Enter a valid email address.'),
    }, ui.TextInput({ text: form.email, placeholder: 'name@example.com', testId: 'forms.email.error' })))),
  pair(
    () => specimen('Columns', ui.Form({ style: 'columns' }, ui.Section({},
      textField('Name', form.columnName),
      textField('Email', form.columnEmail),
      textField('Website', form.columnWebsite),
      ui.Field({ label: 'Newsletter' }, ui.Checkbox({ label: 'Send me news', checked: form.news }))))),
    () => specimen('Stacked', ui.Form({ style: 'stacked' }, ui.Section({},
      textField('Name', form.stackedName),
      textField('Email', form.stackedEmail)))),
  ),
];

/** Rows with icons and subtitles, in each form style. */
function formRowsPage(): View[] {
  const details = (style: 'columns' | 'stacked') => ui.Form({ style }, ui.Section({},
    ui.Field({ label: 'Email', icon: 'mail', subtitle: 'Not verified', help: 'We never share it.' },
      ui.TextInput({ text: form.columnEmail }))));
  return [
    ui.Form({ style: 'grouped' }, ui.Section({ title: 'Icons and subtitles' },
      ui.NavigableRow({
        label: 'Password',
        icon: 'lock',
        iconColor: 'accent',
        subtitle: form.opened,
        value: 'Strong',
        onInvoke: () => form.opened.set('Opened just now'),
      }),
      ui.Field({ label: 'Name', subtitle: 'Shown to people you share with' }, ui.TextInput({ text: form.name })))),
    pair(() => specimen('Columns', details('columns')), () => specimen('Stacked', details('stacked'))),
    ui.Form({ style: 'grouped' }, ui.Section({ title: 'Disabled', enabled: false },
      ui.Field({ label: 'Alerts', icon: 'bell', subtitle: 'Turned off by your organisation' },
        ui.Switch({ on: form.alerts })),
      ui.LabeledContent({ label: 'Storage', icon: 'cloud', subtitle: 'Renews in June' },
        ui.Text({ text: '12 GB', color: 'secondaryLabel' })))),
  ];
}

// --- Pickers -----------------------------------------------------------------

/** What they show is in an autumn that is over, so that today is never in it. */
const picked = {
  design: signal(0),
  enabled: signal(true),
  date: signal<string | null>('2024-10-16'),
  time: signal<string | null>('09:30'),
  starts: signal<string | null>('2024-10-17T09:30'),
  reminder: signal<string | null>(null),
  delivery: signal<string | null>('2024-10-18'),
  month: signal<string | null>('2024-10-23'),
  accent: signal('#336699'),
  highlight: signal('#FFCC0080'),
  tag: signal('#2E9E5B'),
  canvas: signal('#CC5C33'),
};
const TAGS = [
  { color: '#D93A3A', name: 'Urgent' },
  { color: '#E08A1E', name: 'Waiting' },
  { color: '#2E9E5B', name: 'Done' },
  { color: '#2F6FDE', name: 'Planned' },
  { color: '#8A4FD0', name: 'Idea' },
  { color: '#8E8E93', name: 'Archived' },
];

const isWeekend = (date: string) => [0, 6].includes(new Date(`${date}T00:00:00Z`).getUTCDay());

function dates(): View {
  const { enabled } = picked;
  return halves(
    () => ui.Group({ title: 'Fields' }, ui.Form({ style: 'columns' }, ui.Section({},
      ui.Field({ label: 'Date' }, ui.DatePicker({ value: picked.date, enabled })),
      ui.Field({
        label: 'Delivery',
        error: () => (isWeekend(picked.delivery.get()!) ? 'We deliver from Monday to Friday.' : null),
      }, ui.DatePicker({ value: picked.delivery, enabled })),
      ui.Field({ label: 'Time' }, ui.TimePicker({ value: picked.time, enabled })),
      ui.Field({ label: 'Starts' }, ui.DateTimePicker({ value: picked.starts, enabled })),
      ui.Field({ label: 'Reminder' }, ui.DatePicker({ value: picked.reminder, optional: true, enabled }))))),
    () => ui.Group({ title: 'Calendar' }, ui.VStack({ align: 'start' },
      ui.DatePicker({
        value: picked.month,
        pickerStyle: 'calendar',
        disabledWeekdays: ['Saturday', 'Sunday'],
        weekNumbers: true,
        a11yLabel: 'Month',
        enabled,
      }))),
  );
}

/** Wells that open the panel, swatches alone, and the panel in the page. */
function colors(): View {
  const { enabled } = picked;
  return halves(
    () => ui.Group({ title: 'Wells and swatches' }, ui.Form({ style: 'stacked' }, ui.Section({},
      ui.Field({ label: 'Accent' }, ui.ColorPicker({ value: picked.accent, enabled })),
      ui.Field({ label: 'Highlight' }, ui.ColorPicker({ value: picked.highlight, alpha: true, enabled })),
      ui.Field({ label: 'Tag' },
        ui.ColorPicker({ value: picked.tag, pickerStyle: 'swatches', palette: TAGS, enabled })),
      ui.Field({ label: 'Folder' }, ui.ColorPicker({ value: picked.accent, pickerStyle: 'swatches', enabled }))))),
    () => ui.Group({ title: 'Panel' }, ui.VStack({ align: 'start' },
      ui.ColorPicker({
        value: picked.canvas,
        pickerStyle: 'inline',
        alpha: true,
        palette: TAGS,
        a11yLabel: 'Canvas',
        enabled,
      }))),
  );
}

const pickersPage = (samples: () => View) => inDesigns('pickers.design', picked.design, samples,
  ui.Field({ label: 'Enabled' }, ui.Switch({ on: picked.enabled, testId: 'pickers.enabled' })));

// --- Lists -------------------------------------------------------------------

const mailbox = signal<string | null>('inbox');
const files = signal(['report', 'notes']);
const event = signal<string | null>(null);
const added = signal<string[]>([]);

const MAILBOXES = [
  { key: 'inbox', title: 'Inbox', icon: 'mail', detail: '12' },
  { key: 'drafts', title: 'Drafts', icon: 'edit', detail: '3' },
  { key: 'sent', title: 'Sent', icon: 'send' },
  { key: 'archive', title: 'Archive', icon: 'folder', disabled: true },
] as const;
const FILES = [
  { key: 'report', title: 'Report.pdf', icon: 'document' },
  { key: 'notes', title: 'Notes.txt', icon: 'file' },
  { key: 'photo', title: 'Photo.png', icon: 'image' },
  { key: 'budget', title: 'Budget.xlsx', icon: 'grid' },
] as const;
/** The second's subtitle is longer than any row: it keeps to one line. */
const EVENTS = [
  { key: 'review', title: 'Design review', subtitle: 'Tomorrow, 10:00', icon: 'calendar' },
  {
    key: 'notes',
    title: 'Release notes',
    subtitle: 'Draft. Covers the new list rows, pane widths and text padding, and still needs the migration steps, '
      + 'a screenshot from each platform and a last read by whoever is on release duty this week',
    icon: 'document',
  },
  { key: 'sync', title: 'Weekly sync', subtitle: 'Friday, 14:30', icon: 'users' },
] as const;

function listsPage(): View[] {
  // Both ways of building the rows look the same: as tall as all of them.
  const visible = visibleRows.get();
  const sized = (rows: number) =>
    visible ? ({ buildRows: 'visible', maxVisibleRows: rows } as const) : ({ sizing: 'fitContent' } as const);
  return [
    halves(
      () => specimen('Single selection', ui.List({
        ...sized(MAILBOXES.length), label: 'Mailboxes', items: MAILBOXES, key: (m) => m.key, row: ({ key, ...row }) => row,
        selection: mailbox as Signal<any>,
      })),
      () => specimen('Multiple selection', ui.List({
        ...sized(FILES.length), label: 'Files', items: FILES, key: (f) => f.key, row: ({ key, ...row }) => row,
        multiSelection: files as Signal<any>,
      })),
    ),
    halves(
      () => specimen('Rows with detail', ui.List({
        ...sized(EVENTS.length), label: 'Events', items: EVENTS, key: (e) => e.key,
        row: ({ key, ...row }) => ({ ...row, accessory: () => ui.Icon({ icon: 'chevron-right' }) }),
        selection: event as Signal<any>,
      })),
      () => specimen('Empty', framed(ui.List({
        label: 'Items', items: added, key: (title) => title, row: (title) => title,
        buildRows: visible ? 'visible' : 'all',
        empty: ui.EmptyState({
          title: 'No Items',
          icon: 'tray',
          message: 'Items you add appear here.',
          action: 'Add Item',
          onInvoke: () => added.update((all) => [...all, `Item ${all.length + 1}`]),
        }),
      }))),
    ),
    note('A list shows its selection in the accent colours while it has focus and in the unfocused colours '
      + 'otherwise: click one list, and the others show the unfocused state.'),
  ];
}

// --- Tables ------------------------------------------------------------------

interface Process {
  pid: number;
  name: string;
  /** Tenths of a percent. */
  cpu: number;
  /** Megabytes. */
  memory: number;
}

const APPS = ['Mail', 'Music', 'Photos', 'Notes', 'Calendar', 'Terminal', 'Weather', 'Maps'];
/** 10,000 of them, made when the page is first shown. */
const processes = computed(() => times(10_000, (i): Process => ({
  pid: 100 + i,
  name: `${APPS[i % 8]} Helper ${Math.floor(i / 8) + 1}`,
  cpu: (i * 37) % 1000,
  memory: ((i * 7919) % 4096) + 16,
})));
/** "Mail Helper 9" before "Mail Helper 10". */
const byName = (a: Process, b: Process) => {
  const [x, y] = [a, b].map((p) => p.name.toLowerCase().replace(/\d+/g, (n) => n.padStart(9, '0'))) as [string, string];
  return x < y ? -1 : x > y ? 1 : 0;
};
const PROCESS_COLUMNS = [
  { id: 'name', title: 'Name', cell: (p: Process) => p.name, sortBy: byName },
  { id: 'pid', title: 'PID', cell: (p: Process) => p.pid, sortBy: (a: Process, b: Process) => a.pid - b.pid, width: 88 },
  {
    id: 'cpu',
    title: '% CPU',
    cell: (p: Process) => ({ number: (p.cpu / 10).toFixed(1) }),
    sortBy: (a: Process, b: Process) => a.cpu - b.cpu,
    width: 88,
  },
  {
    id: 'memory',
    title: 'Memory',
    cell: (p: Process) => ({ number: `${p.memory} MB` }),
    sortBy: (a: Process, b: Process) => a.memory - b.memory,
    width: 88,
  },
];
const running = signal([102, 105]);
const sort = signal<{ column: string; direction: 'ascending' | 'descending' } | null>({
  column: 'cpu', direction: 'descending',
});
const opened = signal('Nothing opened yet');
const tableDesign = signal(0);

function tables(): View {
  const handle = ui.Table.handle<number>();
  // The 5,000th row in the table's order, whatever the sort.
  const goTo = () => {
    const order = sort.get();
    const compare = PROCESS_COLUMNS.find((c) => c.id === order?.column)?.sortBy;
    const sorted = [...processes.get()];
    if (compare) sorted.sort(order!.direction === 'descending' ? (a, b) => compare(b, a) : compare);
    handle.scrollTo(sorted[4_999]!.pid, 'start');
  };
  return ui.VStack({ gap: 'group' },
    specimen('Processes', framed(ui.Table({
      label: 'Processes',
      items: processes,
      key: (p) => p.pid,
      columns: PROCESS_COLUMNS,
      multiSelection: running,
      sort,
      onActivate: (pids) => {
        const names = processes.get().filter((p) => pids.includes(p.pid)).map((p) => p.name);
        opened.set(`Opened ${names.join(', ')}`);
      },
      handle,
    }), 320)),
    trigger(ui.Button({ label: 'Go to Row 5,000', onInvoke: goTo }), ui.Text({ text: opened })),
    specimen('Empty', framed(ui.Table({
      label: 'Downloads',
      items: [] as Process[],
      key: (p) => p.pid,
      columns: [
        { id: 'name', title: 'Name', cell: (p) => p.name },
        { id: 'size', title: 'Size', cell: (p) => ({ number: `${p.memory} MB` }) },
      ],
      empty: ui.EmptyState({ title: 'No Downloads', icon: 'tray', message: 'Files you download appear here.' }),
    }))),
    note('A click on a column\'s header sorts by it; a second click reverses the order. Rows are built only while '
      + 'they are in view.'),
    note('Native tables are coming to macOS, Windows and Linux; until then the platform builds every row, so these '
      + '10,000 take a while to appear.'),
  );
}

const tablesPage = () => inDesigns('tables.design', tableDesign, tables);

// --- Dialogs -----------------------------------------------------------------

const NONE = 'No result yet';
const answers = {
  alert: signal(NONE),
  destructive: signal(NONE),
  suppression: signal(NONE),
  dialog: signal(NONE),
  files: signal(NONE),
};
const dontAsk = signal(false);
/** What "Don't ask again" was checked with: made without asking from then on. */
let remembered: number | null = null;
const projectName = signal('');

const chose = (titles: string[], index: number | null) =>
  (index === null ? 'Cancelled' : `Chose ${titles[index]}`);

async function askToSave() {
  const answer = await showAlert({
    title: 'Save changes to “Report”?',
    message: 'Your changes will be lost if you don’t save them.',
    buttons: [{ title: 'Save', role: 'default' }, { title: 'Cancel', role: 'cancel' }],
  });
  answers.alert.set(chose(['Save', 'Cancel'], answer));
}

async function askToDelete() {
  const answer = await showAlert({
    title: 'Delete “Report”?',
    message: 'This item will be deleted immediately. You can’t undo this.',
    style: 'warning',
    buttons: [
      { title: 'Archive', role: 'default' },
      { title: 'Delete', role: 'destructive' },
      { title: 'Cancel', role: 'cancel' },
    ],
  });
  answers.destructive.set(chose(['Archive', 'Delete', 'Cancel'], answer));
}

async function askToEmpty() {
  const titles = ['Empty Trash', 'Cancel'];
  if (dontAsk.peek()) {
    answers.suppression.set(`${chose(titles, remembered)} without asking`);
    return;
  }
  remembered = await showAlert({
    title: 'Empty the Trash?',
    message: 'Items in the Trash will be deleted.',
    buttons: [{ title: 'Empty Trash', role: 'destructive' }, { title: 'Cancel', role: 'cancel' }],
    suppression: { title: 'Don’t ask again', checked: dontAsk },
  });
  answers.suppression.set(chose(titles, remembered) + (dontAsk.peek() ? ', won’t ask again' : ''));
}

async function askForProject() {
  const dialog = showDialog({
    title: 'New Project',
    content: () => ui.Form({ context: 'dialog' }, ui.Section({},
      ui.Field({ label: 'Name' }, ui.TextInput({ text: projectName, placeholder: 'Untitled' })))),
    actions: [{ title: 'Create', role: 'default' }, { title: 'Cancel', role: 'cancel' }],
  });
  answers.dialog.set((await dialog.closed) === 0 ? `Created “${projectName.peek()}”` : 'Cancelled');
}

/** The name of a chosen file: a path is text, or the platform's own units where it is no Unicode. */
const fileName = (path: ChosenPath) => (typeof path === 'string' ? path.split(/[/\\]/).pop()! : 'a file');

async function openFile() {
  const [path] = await openFileDialog();
  answers.files.set(path === undefined ? 'Cancelled' : `Opened ${fileName(path)}`);
}

async function saveFile() {
  const path = await saveFileDialog();
  answers.files.set(path === null ? 'Cancelled' : `Saved ${fileName(path)}`);
}

const dialogsPage = () => [
  ui.Group({ title: 'Alerts' },
    trigger(ui.Button({ label: 'Show Alert', testId: 'dialogs.alert', onInvoke: askToSave }),
      result(answers.alert, 'dialogs.alert.result')),
    trigger(ui.Button({ label: 'Show Destructive Alert', testId: 'dialogs.alert-destructive', onInvoke: askToDelete }),
      result(answers.destructive, 'dialogs.alert-destructive.result')),
    trigger(
      ui.Button({ label: 'Show Alert with Suppression', testId: 'dialogs.alert-suppression', onInvoke: askToEmpty }),
      result(answers.suppression, 'dialogs.alert-suppression.result'))),
  ui.Group({ title: 'Dialog with a form' },
    trigger(ui.Button({ label: 'Show Dialog', testId: 'dialogs.dialog', onInvoke: askForProject }),
      result(answers.dialog, 'dialogs.dialog.result'))),
  ui.Group({ title: 'File dialogs' },
    trigger(ui.Button({ label: 'Open…', onInvoke: openFile }), result(answers.files, 'dialogs.files.result'),
      ui.Button({ label: 'Save…', onInvoke: saveFile }))),
  ui.Group({ title: 'Popover' },
    ui.HStack({}, ui.Button({
      label: 'Show Popover',
      onInvoke: () => {
        showDialog({ title: 'Popover', content: () => note('Click outside or press Escape to close it.') });
      },
    }))),
  note('Each idiom orders the buttons and binds Return and Escape: the default button trailing on macOS, leading on '
    + 'Windows, Cancel first on GNOME. A destructive button is never the default.'),
];

// --- Navigation --------------------------------------------------------------

const TABS = ['General', 'Advanced', 'About'];
const tab = signal('0');
const FOLDERS = [
  { key: 'all', title: 'All Notes', icon: 'folder', badge: '8', section: 'Library' },
  { key: 'shared', title: 'Shared', icon: 'users', section: 'Library' },
  { key: 'trash', title: 'Trash', icon: 'delete', section: 'Library' },
] as const;
const folder = signal<string | null>('all');

const navigationPage = () => [
  specimen('Tabs', ui.Tabs({ tabs: TABS.map((title, i) => ({ key: String(i), title })), selected: tab },
    ...TABS.map((title) => note(`The ${title} tab’s content.`)))),
  specimen('Sidebar, content and inspector', framed(ui.NavigationSplit({
    // Narrower panes than a window's, so that the three fit in the page.
    sidebarWidth: { min: 140, ideal: 160, max: 200 },
    inspectorWidth: { min: 160, ideal: 160, max: 200 },
    sidebar: ui.Sidebar({ label: 'Folders', items: FOLDERS, selected: folder }),
    content: Column(
      ui.Text({ text: () => FOLDERS.find((f) => f.key === folder.get())?.title ?? 'All Notes', role: 'title3' }),
      note('The content follows the sidebar\'s selection.'),
    ).gap(6).padding(12),
    inspector: Column(
      ui.Text({ text: 'Inspector', role: 'headline' }),
      note('Shown in an expanded window; hidden below 1000 points.'),
    ).gap(6).padding(12),
  }))),
  ui.Group({ title: 'Toolbar placements' },
    note('This window\'s toolbar holds the three appearance commands (secondary placement) and a search field (search '
      + 'placement). The platform decides where they go: the unified toolbar on macOS, the command bar and its '
      + 'overflow on Windows, the header bar and its primary menu on GNOME.')),
  ui.Group({ title: 'Context menu' },
    ui.Surface({
      padding: 'md',
      background: 'controlBackground',
      borderColor: 'separator',
      a11yLabel: 'Report.pdf',
      contextMenu: [
        'item.duplicate', 'item.rename', 'item.info', 'item.favorite', 'item.restore',
        { submenu: 'Share', items: ['item.mail', 'item.link'] },
        { separator: true },
        'item.trash',
      ],
    }, ui.Text({ text: 'Secondary-click Report.pdf for its menu', wrap: true })),
    trigger(
      ui.Button({
        label: 'Duplicate',
        testId: 'navigation.duplicate',
        onInvoke: () => invokeCommand('item.duplicate'),
      }),
      ui.Text({
        text: () => lastCommand.get() || 'No command yet',
        color: 'secondaryLabel',
        testId: 'navigation.menu.result',
      }))),
];

// --- Feedback ----------------------------------------------------------------

const BANNERS = [
  { severity: 'info', title: 'A new version is available.', action: 'Update' },
  { severity: 'success', title: 'Your changes were saved.' },
  { severity: 'warning', title: 'Storage is almost full.', action: 'Manage' },
  { severity: 'error', title: 'Couldn’t connect to the server.', action: 'Retry' },
] as const;
const banners = BANNERS.map(() => signal(true));
const toast = signal('No toast yet');

const feedbackPage = () => [
  specimen('Banners', ui.VStack({ gap: 'related' },
    ...BANNERS.map((banner, i) => Show(() => banners[i]!.get(), () =>
      ui.Banner({ ...banner, dismissible: true, onDismiss: () => banners[i]!.set(false) }))),
    Show(() => banners.some((b) => !b.get()), () =>
      ui.Button({ label: 'Show All Banners', onInvoke: () => banners.forEach((b) => b.set(true)) })))),
  ui.Group({ title: 'Progress' },
    ui.ProgressView({ value: 0.6, label: 'Exporting…', valueLabel: '60%' }),
    ui.ProgressView({ indeterminate: true, label: 'Syncing…' }),
    ui.ProgressView({ value: 0.25, label: 'Uploading…' })),
  ui.Group({ title: 'Toasts' },
    ui.HStack({ gap: 'control' },
      ui.Button({
        label: 'Show Toast',
        testId: 'feedback.toast',
        onInvoke: () => {
          showToast('Your note was shared.');
          toast.set('Showed a toast');
        },
      }),
      ui.Button({
        label: 'Show Undo Toast',
        testId: 'feedback.toast-undo',
        onInvoke: () => {
          showToast({
            message: 'Note deleted',
            action: { title: 'Undo', onInvoke: () => toast.set('Restored the note') },
          });
          toast.set('Deleted the note');
        },
      }),
      result(toast, 'feedback.toast.result'))),
  pair(
    () => specimen('Empty state with an action', framed(ui.EmptyState({
      title: 'No Documents', icon: 'doc', message: 'Documents you create appear here.', action: 'New Document',
    }))),
    () => specimen('Empty state', framed(ui.EmptyState({
      title: 'No Selection', icon: 'square.dashed', message: 'Select an item to see its details.',
    }))),
  ),
  specimen('Status bar', ui.StatusBar({ text: '12 items', trailingText: 'Synced' })),
];

// --- Layout ------------------------------------------------------------------

/** What the overlay marks. The tints are measurement marks, no theme's colours. */
const METRICS = [
  { name: 'WindowMargin', length: 'windowMargin', tint: '#E63C3C5A' },
  { name: 'Control', length: 'control', tint: '#28AA5A5A' },
  { name: 'Group', length: 'group', tint: '#326EE65A' },
  { name: 'RowInsetHorizontal', length: 'rowInsetHorizontal', tint: '#E6A01E5A' },
] as const;

/**
 * A form whose margins and gaps are bands as large as the metrics they stand
 * for: clear while the overlay is off, so that turning it on moves nothing.
 * Half of the metric on either side makes a band as thick as it.
 */
function metrics(): View {
  const band = (i: number) => {
    const { name, length, tint } = METRICS[i]!;
    return ui.Surface({
      padding: [length, 0.5],
      background: () => (overlay.get() ? tint : '#00000000'),
      a11yHidden: true,
      testId: `layout.metrics.${name.toLowerCase()}`,
    });
  };
  const field = (label: string) => ui.HStack({ gap: 'control', align: 'baseline' },
    ui.Text({ text: label, minWidth: BODY * FIELD_NAME }), ui.TextInput({ a11yLabel: label, grow: true }));
  return ui.VStack({ gap: 'control' },
    Row(
      band(0),
      Column(
        band(0),
        field('Name'),
        band(1),
        field('Email'),
        band(2),
        Row(band(3), ui.Checkbox({ label: 'Remember me' }), Spacer()),
        band(0),
      ).grow(),
      band(0),
    ).align('stretch'),
    Show(() => overlay.get(), () => ui.VStack({ gap: 'related' },
      note('Each band is as large as the metric it names:'),
      ...METRICS.map(({ name, tint }) => ui.HStack({ gap: 'related', align: 'center' },
        ui.Surface({ padding: ['md', 0.5], background: tint, a11yHidden: true }),
        note(name))))),
  );
}

const layoutPage = () => {
  const secondary = (text: string) => ui.Text({ text, color: 'secondaryLabel' });
  return [
    ui.Group({ title: 'Metrics overlay' },
      ui.HStack({ gap: 'control' },
        ui.Text({ text: 'Show metrics' }),
        ui.Switch({ on: overlay, a11yLabel: 'Show metrics', testId: 'layout.metrics.toggle' })),
      metrics()),
    ui.Group({ title: 'VStack' }, ui.VStack({ gap: 'related' },
      ui.Text({ text: 'First' }),
      ui.Text({ text: 'Second, Space::Related below the first', wrap: true }),
      ui.Text({ text: 'Third' }))),
    ui.Group({ title: 'HStack, baseline alignment' }, ui.HStack({ gap: 'control', align: 'baseline' },
      ui.Text({ text: 'Label' }),
      ui.TextInput({ placeholder: 'Field', a11yLabel: 'Baseline field' }),
      ui.Button({ label: 'Button' }),
      ui.Text({ text: 'Caption', role: 'caption' }))),
    ui.Group({ title: 'Grid' }, ui.Grid({ columns: ['fit', 'fill'], rowGap: 'related', columnGap: 'control' },
      secondary('Kind'), ui.Text({ text: 'Document' }),
      secondary('Size'), ui.Text({ text: '1.2 MB' }),
      secondary('Modified'), ui.Text({ text: 'Yesterday' }))),
    ui.Group({ title: 'Page widths' },
      note('A page grows to the theme\'s readable width and centres beyond it; a full-width page (a split view, an '
        + 'editor) takes the whole window.')),
    ui.Group({ title: 'Inset' }, ui.Inset({ insets: 'windowMargin' },
      ui.Surface({ padding: 'md', background: 'controlBackground' },
        ui.Text({ text: 'Inset by the window margin', wrap: true })))),
  ];
};

// --- Design kit --------------------------------------------------------------

function kitPage(): View[] {
  const kit = (name: string, state: ControlsState, body?: number) => {
    const page = `kit.${name.toLowerCase()}`;
    return ui.VStack({ gap: 'group' }, buttonGroup(page, body), toggleGroup(page, state, body));
  };
  const titled = (title: string, content: View) =>
    ui.VStack({ gap: 'sectionHeader' }, ui.Text({ text: title, wrap: true, role: 'title3' }), content);
  return [
    titled('Platform', kit('Platform', kitControls[0]!)),
    ...KITS.map(([name, theme], i) => titled(name, ThemeScope({ theme }, kit(name, kitControls[i + 1]!, KIT_BODIES[i])))),
  ];
}

// --- The window --------------------------------------------------------------

/** The page's test id, its title and what is on it. */
function page(id: PageId): [name: string, title: string, body: View[]] {
  if (id === 'controls' && showPickers.get()) return ['pickers', 'Pickers', pickersPage(dates)];
  if (id === 'controls' && showColors.get()) return ['colors', 'Color pickers', pickersPage(colors)];
  if (id === 'text' && showTerminal.get()) return ['terminal', 'Terminal', terminalPage()];
  if (id === 'lists' && showTables.get()) return ['tables', 'Tables', tablesPage()];
  const bodies: Record<PageId, () => View[]> = {
    controls: controlsPage,
    text: textPage,
    forms: formRows.get() ? formRowsPage : formsPage,
    lists: listsPage,
    dialogs: dialogsPage,
    navigation: navigationPage,
    feedback: feedbackPage,
    layout: layoutPage,
    kit: kitPage,
  };
  return [id, PAGES.find((p) => p.id === id)!.title, bodies[id]()];
}

function content(): View {
  return Dyn(() => {
    const id = selection.get() ?? 'controls';
    const [name, title, body] = page(id);
    // The state matrices use the whole width; the rest keep a readable column.
    const full = id === 'controls' || id === 'kit' || id === 'navigation';
    // Another page is another view, however alike their controls are.
    return ui.Page({ key: name, contentWidth: full ? 'full' : 'readable', gap: 'group' },
      ui.Text({ text: title, role: 'title1', testId: `nav.${name}` }), ...body);
  }).grow();
}

function sidebar(): View {
  const shown = computed(() => {
    const query = filter.get().trim().toLowerCase();
    return PAGES.filter((p) => p.title.toLowerCase().includes(query));
  });
  const none = computed(() => shown.get().length === 0);
  // A page that is filtered out stays selected.
  return Dyn(() =>
    none.get()
      ? Column(ui.Text({ text: 'No Results', role: 'headline', color: 'secondaryLabel' })).padding(12)
      : ui.Sidebar({
        label: 'Gallery',
        selected: selection as Signal<string | null>,
        items: () => shown.get().map(({ id, ...item }) => ({ ...item, key: id, testId: `sidebar.${id}` })),
      })).grow();
}

/** A View menu command that shows `page` with `on` turned around. */
function toggles(on: Signal<boolean>, page: PageId, others: Signal<boolean>[] = [], always = false) {
  return {
    checked: () => on.get(),
    onInvoke: () => {
      on.update((v) => !v);
      for (const other of others) other.set(false);
      if (always || on.peek()) selection.set(page);
    },
  };
}

const sample = (done: string) => ({ onInvoke: () => lastCommand.set(done) });

run({
  title: 'Controls',
  width: 960,
  height: 640,
  minWidth: 480,
  minHeight: 400,
  // Declared once: the menu bar, the toolbar and the context menu name them.
  commands: {
    standard: true,
    groups: [
      {
        group: 'view',
        items: [
          ...APPEARANCES.map(({ id, title, icon }) => ({
            id: `appearance.${title.toLowerCase()}`,
            title,
            icon,
            help: `Show the gallery in the ${title} appearance`,
            checked: () => appearance.get() === id,
            onInvoke: () => appearance.set(id),
          })),
          {
            id: 'view.metrics',
            title: 'Show Metrics Overlay',
            icon: 'grid',
            checked: () => overlay.get(),
            onInvoke: () => overlay.update((on) => !on),
          },
          {
            id: 'view.form-rows',
            title: 'Show Form Rows',
            icon: 'list',
            help: 'Show rows with icons and subtitles on the Forms page',
            ...toggles(formRows, 'forms'),
          },
          {
            id: 'view.pickers',
            title: 'Show Pickers',
            icon: 'calendar',
            help: 'Show the date and time pickers on the Controls page',
            ...toggles(showPickers, 'controls', [showColors]),
          },
          {
            id: 'view.colors',
            title: 'Show Color Pickers',
            help: 'Show the color pickers on the Controls page',
            ...toggles(showColors, 'controls', [showPickers]),
          },
          {
            id: 'view.visible-rows',
            title: 'Build Only Visible Rows',
            icon: 'list',
            help: 'Build only the visible rows of the lists on the Lists page',
            ...toggles(visibleRows, 'lists', [showTables], true),
          },
          {
            id: 'view.tables',
            title: 'Show Tables',
            icon: 'grid',
            help: 'Show the tables on the Lists page',
            ...toggles(showTables, 'lists'),
          },
          {
            id: 'view.terminal',
            title: 'Show Terminal',
            icon: 'terminal',
            help: 'Show a terminal replaying a recorded session on the Text page',
            ...toggles(showTerminal, 'text'),
          },
        ],
      },
      {
        group: { title: 'Item' },
        items: [
          { id: 'item.duplicate', title: 'Duplicate', icon: 'copy', ...sample('Duplicated Report.pdf') },
          { id: 'item.rename', title: 'Rename…', icon: 'edit', ...sample('Renamed Report.pdf') },
          {
            id: 'item.info',
            title: 'Get Info',
            icon: 'info',
            shortcut: 'primary+i',
            ...sample('Showed the info of Report.pdf'),
          },
          { id: 'item.favorite', title: 'Favorite', checked: true, ...sample('Report.pdf is a favorite') },
          {
            id: 'item.restore',
            title: 'Restore Earlier Version',
            icon: 'clock',
            enabled: false,
            ...sample('Restored Report.pdf'),
          },
          { id: 'item.mail', title: 'Mail', icon: 'mail', ...sample('Mailed Report.pdf') },
          { id: 'item.link', title: 'Copy Link', icon: 'link', ...sample('Copied a link to Report.pdf') },
          {
            id: 'item.trash',
            title: 'Move to Trash',
            icon: 'delete',
            role: 'destructive',
            ...sample('Moved Report.pdf to the Trash'),
          },
        ],
      },
    ],
  },
  toolbar: [
    { flexibleSpace: true },
    ...APPEARANCES.map(({ title }) => ({
      command: `appearance.${title.toLowerCase()}`, placement: 'secondary' as const,
    })),
    { search: filter, prompt: 'Search' },
  ],
}, () => {
  const window = useWindow();
  // The title names the page.
  effect(() => window.setTitle(PAGES.find((p) => p.id === (selection.get() ?? 'controls'))!.title));
  // The first run leaves the appearance to the system.
  let first = true;
  effect(() => {
    const to = appearance.get();
    if (!first) window.setAppearance(to);
    first = false;
  });
  return ui.NavigationSplit({ sidebar: sidebar(), content: content(), autosave: 'gallery.sidebar', grow: true });
});
