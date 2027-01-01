// Faults put in one at a time, and the test that has to find each:
//   node test/mutants.mjs [words of a fault's name]     (or bun)
// By hand, not in CI: after a change to the renderer, or to a test named here.
// Each runs in a copy of the packages, in a temporary directory.
import { spawn } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const RENDERER = 'aluminium-react/renderer.js';
const SEAM = 'aluminium-ts/index.js';
const INDEX = 'aluminium-react/index.js';
const LISTS = 'aluminium-react/rows.js';
const ROWS = 'aluminium-ts/rows.js';
const REFRESH = 'aluminium-react/refresh.js';
const VERSION = 'aluminium-react/version.js';
const MISSING = 'aluminium-ts/host/missing.js';
const DEV = 'aluminium-ts/dev.js';
const JSX = 'aluminium-ts/host/jsx.js';
const LOADER = 'aluminium-ts/host/dev.js';
const CELLS = 'aluminium-ts/cells.js';
const SHELL = 'aluminium-ts/shell.js';
const mutants = {
  'a new version is not rendered apart first': [DEV, 'for (const { view, win } of all) view.outside.trial(win);', '', 'refresh', 'a version that throws as it renders'],
  'that has effects': [RENDERER, 'React.createElement(React.Fragment, null, root._element, React.createElement(Never))', 'root._element', 'refresh', 'all effects run again'],
  'what a refused version told stays': [REFRESH, 'if (by === mark) runtime', 'runtime', 'refresh', 'a version that failed counts for nothing'],
  'the new code gets the old props first': [REFRESH, '        next(root);\n        if (update', '        if (update', 'refresh', 'each of several windows'],
  'a window that goes is rendered once more': [DEV, "      for (const { rootNode } of ends) I.guard('error while closing a view', () => rootNode.view.outside.close());\n", '', 'refresh', 'each of several windows'],
  'what began anew is not named': [REFRESH, 'findStale(root.current, update.staleFamilies)', '0', 'refresh', 'a component whose hooks changed'],
  'a clean-up may do nothing any more': [DEV, '    ending = old;\n', '', 'refresh', 'all effects run again'],
  'a context is another one': [REFRESH, '  seam.lasting(\n    () => React.createContext(value),', '  ((make) => make())(\n    () => React.createContext(value),', 'refresh', 'what is below a context'],
  'its default stays the first': [DEV, '    for (const swap of generation.swaps.splice(0)) swap();\n', '', 'refresh', 'what is below a context'],
  'what React shows ends with the window\'s code': [SEAM, 'if (dev !== null) win.kept ??= __detached(createReactiveScope);', '', 'refresh', 'rows, dialogs, refs'],
  'a dialog closes': [SEAM, 'shell.showDialog(options, true)', 'shell.showDialog(options)', 'refresh', 'rows, dialogs, refs'],
  'a ref is the old code\'s': [SEAM, 'makeHandle: (kind) => nobodys(() => Object.assign(ui[kind]?.handle?.() ?? component(kind).handle(), { _stays: true })),', 'makeHandle: (kind) => Object.assign(ui[kind]?.handle?.() ?? component(kind).handle(), { _stays: true }),', 'refresh', 'rows, dialogs, refs'],
  'state stays where none is to': [RENDERER, '(anew ? 1 : 0)', '0', 'refresh', 'where dev mode is to keep no state'],
  'a timer of what is tried out never comes': [DEV, "if (generation.state === 'over' || generation.state === 'dropped') return set", "if (generation.state === 'over' || generation.state === 'dropped' || (generation.starting && I.rendering())) return set", 'refresh', 'a timer that a component starts'],
  'a timer of what is tried out does not wait': [DEV, "        if (generation === null) return set(callback, ...rest);", "        if (generation === null || (generation.starting && I.rendering())) return set(callback, ...rest);", 'refresh', 'a timer that a component starts'],
  'rows are not tried out': [RENDERER, 'if (trying === null) return null;', 'return null;', 'refresh', 'a version whose rows throw'],
  'what is in rows is not tried out': [RENDERER, 'return portalInto(cells, new Container());', 'return [];', 'refresh', 'a version whose rows throw'],
  'the mark of what is tried out is for all roots': [RENDERER, "  for (const shown of [React.createElement(Trying, { value: trying }, element), null]) {", "  Trying._currentValue = trying;\n  queueMicrotask(() => (Trying._currentValue = null));\n  for (const shown of [element, null]) {", 'refresh', 'the List of the running version'],
  'what the running version asks for in a trial is the new one\'s': [DEV, '    if (acting?.starting && inApp === live && least(known) === live && I.rendering()) return live;\n', '', 'refresh', 'the Table of the running version'],
  'what the new version asks for in a trial is the running one\'s': [DEV, 'inApp === live && least(known) === live && I.rendering()', 'I.rendering()', 'refresh', 'what a new version asks for as it renders'],
  'nothing says that a row was tried': [RENDERER, 'if (!trying.byRows.has(error) || ', 'if (true || ', 'refresh', 'a version whose rows throw'],
  'rows are tried out as they are not sorted': [ROWS, '    if (by) items.sort(by);\n    const first', '    const first', 'refresh', 'a version whose rows throw'],
  'effects that are due run as those of the new version': [DEV, 'win.rootNode?.view.outside?.settle?.()', 'undefined', 'refresh', 'an effect of the version that runs'],
  'a computed value ends before the clean-ups': [DEV, "kind === 'computed' ? 'late' : 'scope'", "'scope'", 'refresh', 'a clean-up of old code reads'],
  'what a clean-up asks for is shown': [DEV, 'const late = shell.endRequests((by) => by === old);', 'const late = { requests: 1, dialogs: 1 };', 'refresh', 'a clean-up of old code reads'],
  'what was answered is asked': [SHELL, '(requests.has(id) ? (request.op = make(id)) : null)', '(request.op = make(id))', 'refresh', 'a clean-up of old code reads'],
  'an effect of a clean-up stays': [DEV, 'if (ending !== null && keeping === 0 && makerIn(here()) === ending) return', 'if (false) return', 'refresh', 'a clean-up of old code reads'],
  'a clean-up of old code keeps something new': [DEV, 'if (!generation || generation === ending) return slot?.value;', 'if (!generation) return slot?.value;', 'refresh', 'a clean-up of old code reads'],
  'nothing says that null was thrown': [DEV, 'if (error === LATE) described', 'if (error === LATE || error === null) described', 'refresh', 'what is thrown is no error'],
  'the timers of React are the app\'s': [DEV, 'return !markIn(line) && host.engines.some(begins(place));', 'return false;', 'refresh', 'a save while React waits'],
  'a hook in a .ts file is not told of': [JSX, '  if (!names && !isJsx(file) && !CALLS_A_HOOK.test(text)) return null;', '  if (!isJsx(file)) return null;', 'refresh', 'what is below a context'],
  'a place is that in what was compiled': [LOADER, '  return found?.originalLine === undefined ? { line, column }', '  return true ? { line, column }', 'refresh', 'a mistake in a file'],
  'a row that gets another cell has new components': [LISTS, '    let cell = this.shown.get(id);', '    let cell = undefined;', 'rows', 'what is in the rows keeps its state'],
  'a cell that is released stays': [LISTS, 'if (this.visible) cell.goes = this.ask();', '', 'rows', '4: nothing is held after 10,000 rows'],
  'it goes before the core may ask again': [LISTS, 'cell.goes = this.ask();\n    });', 'cell.goes = this.ask() - 1;\n      this.answered(cell.goes);\n    });', 'hidden', 'core holds: VStack'],
  'nothing goes while more is released': [ROWS, '    this.how.cells?.host.answered(this.answers);\n    this.waiting = this.asked;', '    this.waiting = this.asked;\n    if (!this.asked) this.how.cells?.host.answered(this.answers);', 'rows', '4: nothing is held after 10,000 rows'],
  'an answer that is on its way will do': [ROWS, 'if (!I.isApart(this.timer)) this.asked = true;', 'if (false) this.asked = true;', 'rows', 'an answer from before'],
  'each question of a turn has an answer of its own': [ROWS, 'if (!I.isApart(this.timer)) this.asked = true;', 'this.asked = true;', 'rows', 'what a component in a row keeps goes'],
  'a cell of a row that went stays': [LISTS, '        this.shown.delete(id);\n        // The core', '        // The core', 'rows', 'an edit of a RowStore'],
  'cells are not told of new rows': [ROWS, '    }\n    this.tellHost();\n  }', '    }\n  }', 'rows', 'a signal that `accessory` reads'],
  'a signal that changes no record is not told of': [ROWS, 'if (changed || this.how.cells) ', 'if (changed) ', 'rows', 'a signal that `accessory` reads'],
  'nor of new items': [ROWS, '        this.tellHost();\n        this.how.cells?.rowsAre', '        this.how.cells?.rowsAre', 'rows', 'a component in a row keeps its state'],
  'every cell renders at each change': [LISTS, 'cell.made === cell.entry.made', 'false', 'rows', 'an edit of a RowStore'],
  'the functions of the first render stay': [LISTS, '    this.views = views;', '    if (this.views.size === 0) this.views = views;', 'rows', 'a theme, several views'],
  'a cell shows an item that its row could not': [LISTS, 'cell.entry.failed || ', '', 'rows', '`row` or `accessory` that throws'],
  'rows of a store follow nothing after a render': [ROWS, 'for (const entry of this.stale) if (this.make(entry)) changed.add(entry);', '', 'rows', 'rows of a RowStore go on'],
  'rows of a store of a table follow nothing after a render': [ROWS, 'for (const entry of this.stale) if (this.make(entry)) changed.add(entry);', '', 'table', 'a row of a RowStore goes on'],
  'all rows of a store are made again': [ROWS, 'for (const entry of this.stale) if', 'for (const entry of this.shown) if', 'rows', 'only those of 10,000 rows of a RowStore'],
  'a file with another ending is not looked for': [MISSING, "near === null ? ''", "true ? ''", 'start', 'a file is imported by its whole name'],
  'a command for any package': [MISSING, 'return OURS.has(name) ?', 'return true ?', 'start', 'a package that is not installed'],
  'only the first copy of React is named': [MISSING, 'if (!places.has(real))', 'if (places.size === 0)', 'start', 'two copies of React'],
  'the copy that shows the app is not looked at': [RENDERER, ", import.meta.resolve?.('react-reconciler')]", ']', 'start', 'two copies of React'],
  'one copy of React is two': [RENDERER, 'copies.length > 1', 'copies.length > 0', 'start', 'where there is one React'],
  'any React will do': [VERSION, 'if (minor(React.version) !== minor(FOR))', 'if (false)', 'start', 'another React than the package'],
  'a patch of React is another one': [VERSION, "split('.', 2)", "split('.', 3)", 'start', 'another React than the package'],
  'a name is imported from React itself': [INDEX, "import { React } from './version.js';", "import { React } from './version.js';\nimport { use as _ } from 'react';", 'start', 'another React than the package'],
  'where an element is written is not said': [RENDERER, "React.captureOwnerStack?.() ?? ''", "''", 'start', 'a prop that is not there'],
  'nor in dev mode': [RENDERER, 'told: withStack(explained(error), componentStack)', 'told: explained(error)', 'refresh', 'a version that throws as it renders'],
  'nothing is meant by a slip': [SEAM, "return found ? `: did you mean '${found}'?` : '';", "return '';", 'slips', 'a prop that is not there'],
  'what is hardly like it is meant': [SEAM, 'Math.floor(name.length / 3) + 1', 'name.length', 'slips', 'a prop that is not there'],
  'a dialog does not say what the toolbar does': [INDEX, 'dismissal, toolbar, window: win.handle', 'dismissal, window: win.handle', 'package', 'a dialog says what the toolbar does'],
  'each row has a function of its own': [ROWS, 'factory(entry, 0, cells.host)', 'factory(entry, 0, () => cells.host.show(entry, 0, 0))', 'rows', 'a render of the parent with new functions'],
  'a row without an accessory has an empty one': [ROWS, 'if (isShown(cells?.views.get(0)?.(entry.item)))', 'if (cells?.views.has(0))', 'rows', 'a row without an accessory'],
  'what was on its way to a row that left is a fault': [RENDERER, '  if (batch <= taken.get(error.UnknownNode)) return true;\n', '', 'rows', 'what was on its way'],
  'what is sent to it later is none': [RENDERER, 'if (batch <= taken.get(error.UnknownNode))', 'if (taken.has(error.UnknownNode))', 'rows', 'what was on its way'],
  'a refusal that comes first is told': [RENDERER, 'batch <= taken.get(id) || say()', 'say()', 'rows', 'a refusal that comes before'],
  'what a row that is there misses is not told': [RENDERER, 'batch <= taken.get(id) || say()', '0', 'rows', 'a refusal that comes before'],
  'nor what the cell itself does': [RENDERER, 'missing ? homeOf(missing) : [...homes].find(({ id }) => id === error.UnknownNode)', 'missing && homeOf(missing)', 'rows', 'a refusal that comes before'],
  'nor once the core has answered': [ROWS, 'this.then.shift()[1]();', 'this.then.shift();', 'rows', '4: nothing is held after 10,000 rows'],
  'what left with a list is kept': [ROWS, 'for (const [, then] of this.then.splice(0)) then();', '', 'rows', 'what was on its way'],
  'only what is in the cell was on its way': [RENDERER, 'const ids = [this.id];', 'const ids = [];', 'rows', 'what was on its way'],
  'a refused selection stays': [LISTS, '      } finally {\n        this.settle();\n', '      } finally {\n', 'rows', 'a selection that the app says'],
  'the selection of the last render is not written': [LISTS, '      this.now = selected;\n    }\n    this.settle();', '      this.now = selected;\n    }', 'rows', 'a selection that the app says'],
  'the handler of the first render hears of a selection': [LISTS, '    latest.current = props;\n', '', 'rows', 'a selection that the app says'],
  'an unset prop of a plain view stays': [SEAM, "const prop = value === 'Null' ? m.view.spec.props.get(name).unset : value;", "const prop = value === 'Null' ? null : value;", 'parity', 'each prop of each kind'],
  'one that cannot be unset is not made anew': [SEAM, 'return [...old.values.keys()].every((name) => view.values.has(name) || old.spec.props.get(name).unset !== null);', 'return true;', 'parity', 'each prop of each kind'],
  'a shape with a handler asks for nothing': [SEAM, "(props.onPointer === undefined || props.pointerEvents !== undefined ? props : { ...props, pointerEvents: { press: true, drag: true } })", 'props', 'views', 'a shape tells of presses'],
  'a press comes as it is on the wire': [SEAM, '    value = pointerEvent(payload);\n', '', 'views', 'a shape tells of presses'],
  'an image without a picture is taken': [SEAM, "if ((props.src === undefined) === (props.symbol === undefined)) throw", 'if (false) throw', 'views', 'what they do not take'],
  'a prop that is null is given to the builder': [SEAM, 'if (value === null && unset[0] !== null) throw', 'if (false) throw', 'views', 'what they do not take'],
  'what is in a box is put in a slot': [SEAM, 'slot: nodes.get(id)?.view.spec?.plain ? undefined : slot', 'slot', 'parity', 'each prop of each kind'],
  'a box that is clicked takes keys only at first': [SEAM, 'takesKeys ? { ...props, focusable: true } : props', 'props', 'views', 'a box takes the keyboard'],
  "a view has nothing of its builder's own style": [SEAM, '    this.style = { ...spec.style };', '    this.style = {};', 'parity', 'each prop of each kind'],
  'a scroll view says that it grows': [SEAM, "style: { align_self: 'Stretch' }", "style: { flex_grow: 1, align_self: 'Stretch' }", 'fills', 'react: in a column a said grow wins'],
  'a radius for each corner is one of another prop': [SEAM, "(typeof radius === 'object' ? ['cornerRadii', 'CornerRadii'] : ['cornerRadius', 'CornerRadius'])", "['cornerRadius', 'CornerRadius']", 'parity', 'each prop of each kind'],
  'a scroll view takes two': [SEAM, "slot: { name: 'content', single: true }", "slot: { name: 'content', single: false }", 'views', 'what they do not take'],
  'a spacer takes what it has no use for': [SEAM, 'if (other !== undefined) throw', 'if (false) throw', 'views', 'what they do not take'],
  'a layout prop of a box stays': [SEAM, "    if (json === (m.style || STYLE_DEFAULT)) return;", "    if (json === (m.style || STYLE_DEFAULT) || json === STYLE_DEFAULT) return;", 'parity', 'each prop of each kind'],
  'an edit of a text area is not numbered': [SEAM, "    editor: name === 'TextArea',", '    editor: false,', 'traces', 'is shown, in a text area'],
  'a text area is no two-way control': [SEAM, "const reportedBy = prop === 'text' ? 'TextChanged' : null;", 'const reportedBy = null;', 'inputs', 'in a text area'],
  'a first value that comes later counts': [LISTS, 'signal(valueOf(kind, this.kept(kind)))', 'signal(props[defaultOf(kind)] ?? valueOf(kind, this.kept(kind)))', 'rows', 'from any way to say'],
  'a first value is given on': [LISTS, '    delete given[defaultOf(name)];\n', '', 'rows', 'from any way to say'],
  'a key without a row is handed on': [LISTS, 'now.says?.filter(isRow)', 'now.says?.filter(() => true)', 'selection', 'one of an array'],
  'it is looked at again only when React renders': [ROWS, '        this.how.cells?.rowsAre(this.isRow);\n', '', 'selection', 'one of a RowStore'],
  'the app does not hear that a row went': [LISTS, 'peek()).filter(isRow);\n    let keys', 'peek());\n    let keys', 'selection', 'one of an array'],
  'a disabled row can be selected': [ROWS, 'this.mayActOn([String(key)])', 'this.byKey.has(String(key))', 'selection', 'a disabled row'],
  'a row that a signal disables is not looked at': [ROWS, '                this.how.cells?.rowsAre(this.isRow); // it may be disabled now, or enabled\n', '', 'selection', 'a signal that disables'],
  'more is handed on than the mode allows': [LISTS, '.slice(0, now.most)', '', 'selection', 'the mode does not allow'],
  'a first value does not wait': [LISTS, 'this.waits = selected.first;', 'this.waits = selected.first.filter(isRow);', 'selection', 'a first selection waits'],
  'it waits though the user has selected': [LISTS, '|| !sameKeys(this.had.filter(this.isRow), has)) this.waits = [];', '&& false) this.waits = [];', 'selection', 'a first selection waits'],
  'a row that goes ends the wait of others': [LISTS, 'if (this.had.every(this.isRow) || !sameKeys(this.had.filter(this.isRow), has)) this.waits', 'this.waits', 'selection', 'a first selection waits'],
  'a sidebar hands on a key without a row': [LISTS, 'given.selected = null;', '{}', 'selection', 'Sidebar'],
  'nor looks at items that are signals again': [LISTS, 'if (!first) untrack(() => again((n) => n + 1));', '', 'selection', 'Sidebar'],
  'nor ends the wait when the user selects': [LISTS, '        wait(null);\n        onSelect?.(key);', '        onSelect?.(key);', 'selection', 'Sidebar'],
  'nor waits with a first value': [LISTS, 'if (isRow(waits)) given.selected = waits;', '', 'selection', 'Sidebar'],
  'a cell is attached before what is in it': [ROWS, '  else build.whenFilled(id, attach);', '  else attach();', 'rows', 'late: a row that went before'],
  'a cell that was never attached is only forgotten': [ROWS, '(held.attached ? I.forget : I.remove)(held.content)', 'I.forget(held.content)', 'rows', 'late: a row that went before'],
  'a row that waits hides the list': [LISTS, 'createElement(Suspense, null, cell.element)', 'cell.element', 'rows', 'a row that waits has an empty cell'],
  'a list that is shown again does not ask': [LISTS, '    if (!visible) return;\n', '    return;\n', 'rows', 'released while the list is hidden'],
  'a hidden list is not seen to be': [LISTS, '    return () => cells.see(false);\n', '', 'rows', 'released while the list is hidden'],
  'React loses cells that it hid': [LISTS, 'return createElement(Portals, { cells, shown: [...cells.shown.values()] });', 'return Portals({ cells, shown: [...cells.shown.values()] });', 'rows', 'when one went before'],
  'a sort or a layout that the app refuses stays': [LISTS, '        choice.write(latest.current);', '', 'table', 'whatever the user does'],
  'a layout is put back only where it is a sort': [LISTS, '        choice.write(latest.current);', "        if (on !== 'onColumnsChange') choice.write(latest.current);", 'table', 'a layout that the app says'],
  'a layout that nobody gave is none': [LISTS, ' ?? this.nothing)', ')', 'table', 'changes that come before'],
  'a first layout that comes later counts': [LISTS, '    if (this.own) return { source', '    this.first ||= props[defaultOf(this.name)] !== undefined;\n    if (this.own && !this.first) return { source', 'table', 'a layout that comes later'],
  'a column is only its function': [ROWS, '.flatMap((c) => [c.id, c.cell])', '.map((c) => c.cell)', 'table', 'two columns with one `cell`'],
  'each header sorts': [LISTS, '      rest.sortable ??= rest.sortBy !== undefined || props.onSort !== undefined;\n', '', 'table', 'a header sorts'],
  'a column of views needs a text': [LISTS, '        rest.cell ??= NO_TEXT;\n', '', 'table', 'a cell without a view'],
  'a cell without a view has an empty one': [ROWS, 'if (isShown(hosted?.views.get(slot)?.(item)))', 'if (hosted?.views.has(slot))', 'table', 'a cell without a view'],
  'a view is of the place of its column': [ROWS, 'const { id: slot } = columns[i];', "const slot = (tableRecord.ids ??= columns.map((c) => c.id))[i];", 'table', 'every change of rows and columns, rows visible'],
  'a handler of the first render': [RENDERER, '=> inst.props[prop]?.(value, more));', '=> (inst.oldest ??= inst.props)[prop]?.(value, more));', 'apps', '2, 7: counter'],
  'an event is not rendered before the next': [RENDERER, 'if (handling === 0) flush();', '', 'apps', '2, 7: counter'],
  'a window that closes does not unmount': [RENDERER, '    this._closed = true;', '    return;', 'traces', 'R6: a window closes'],
  'what is removed is not forgotten here': [RENDERER, '  seam.forget(inst.node);\n  inst.node = null;', '  inst.node = null;', 'lifetimes', '4: nothing is held after teardown'],
  'what is removed is not removed in the core': [RENDERER, '  seam.remove(inst.node.id);\n  home.sent', '  home.sent', 'lifetimes', '4: nothing is held after teardown'],
  'what is followed is not ended': [SEAM, "    if (m.outsideScope) dispose(m.outsideScope, 'a view');\n    m.outsideScope = null;", '    m.outsideScope = null;', 'package', 'a signal given as a prop'],
  'a refused value is not put back': [RENDERER, '        answer(inst);\n', '', 'apps', '5, 7: form: Select'],
  'nor one that no handler answers': [RENDERER, 'if (!inst.view.user.has(event)) answer(inst);', '', 'apps', '5, 7: form: Slider'],
  'a first value counts at each render': [RENDERER, '    if (before?.has(name)) view.values.set(name, seam.now(before.get(name)));\n    else if (before !== null) view.values.delete(name);\n', '', 'values', 'each two-way prop'],
  'a first value that comes later is written': [RENDERER, '    inst.users.add(name);\n', '', 'values', 'each two-way prop'],
  'what the user has is not taken back': [RENDERER, '      if (were.has(name)) (inst.answering ??= new Set()).add(name);\n', '', 'values', 'each two-way prop'],
  'a repair writes what the user has': [SEAM, "      if (part === 'values' && users.has(name)) return true;\n", '', 'values', 'each two-way prop'],
  'the words are written only once': [RENDERER, "if (inst.kind === 'Text' && inst.children.length > 0)", "if (inst.kind === 'Text' && inst.node === null && inst.children.length > 0)", 'apps', '2, 7: counter'],
  'a new child is put last': [RENDERER, '  else place(parent, child, nextOf(child));', '  else place(parent, child, null);', 'apps', '1, 2, 7: editor'],
  'a prop is not checked while rendering': [RENDERER, '    if (kind !== SLOT) componentOf(kind, props);\n', '', 'lifetimes', '5, 4: fraction'],
  'a slot for one takes two': [RENDERER, '  if (count > 1) throw', '  if (false) throw', 'lifetimes', '5, 4: second'],
  'the root of a closed window renders': [RENDERER, "    if (this._closed) throw new Error('render(): the window of this root is closed');\n", '', 'review', 'the root of a window'],
  'a name of the config is missing': [RENDERER, '  suspendOnActiveViewTransition() {},\n', '', 'host-config', 'host config'],
  'the first frame has a second batch': [RENDERER, '    this._show(this._element);\n  }', '    setTimeout(() => this._show(this._element));\n  }', 'apps', '7: counter: the first frame'],
  'a select with other items is as before': [SEAM, 'const other = isOther(old, view);', 'const other = false;', 'refusal', 'a choice on its way'],
  'a dialog is shown at each set-up': [INDEX, '      if (!there) return;\n', '', 'package', 'a dialog that goes in the turn'],
  'a refused op is not repaired': [RENDERER, '    seam.beforeFlush(faulty, repairAll);\n    return false;', '    return false;', 'repair', 'a prop is lost'],
  'a refused change makes the widget anew': [RENDERER, 'const anew = !isThere || batch === inst.whole || !!known?.anew;', 'const anew = true;', 'repair', 'a prop is lost'],
  'a refused node is only written again': [RENDERER, 'const anew = !isThere || batch === inst.whole || !!known?.anew;', 'const anew = false;', 'repair', 'props, creates, inserts, moves and removes: each op is lost, named'],
  'what was being made only has its values again': [RENDERER, '!isThere || batch === inst.whole || !!known?.anew', '!isThere || !!known?.anew', 'repair', 'the same back: each op is lost, named'],
  'an op of another kind is for the node it names, there or not': [SEAM, 'if (!OPS.has(name)) return !outsider.has(node);', 'if (!OPS.has(name)) return false;', 'repair', 'a removal is lost, strange'],
  'one of another kind is for nobody': [SEAM, 'if (!OPS.has(name)) return !outsider.has(node);', 'if (!OPS.has(name)) return true;', 'repair', 'the core names the node of an op'],
  'one of another kind is of the record alone': [SEAM, 'OF_RECORDS.includes(name) && stale.includes(node)', 'stale.includes(node)', 'repair', 'so it is where that may have been of a record'],
  'what comes beside it does not try again': [RENDERER, '  changedIn(parent, child);\n}\n\nfunction take', '}\n\nfunction take', 'repair', 'tried again with the next change beside it: append'],
  'what goes beside it does not try again': [RENDERER, '  else if (placeOf(parent) !== null) unplace(child);\n  changedIn(parent, child);', '  else if (placeOf(parent) !== null) unplace(child);', 'repair', 'tried again with the next change beside it: take'],
  'only a window is tried again with what is in it': [RENDERER, 'homeOf(inst).broken || inst.broken || inst.node === null', 'homeOf(inst).broken || inst.node === null', 'repair', 'tried again with the next change beside it: append'],
  'the handle of what is gone waits': [RENDERER, '    seam.endHandle(inst.handle);\n', '', 'review', 'a late call on the handle'],
  'the handle of what is gone keeps it': [RENDERER, "    Object.assign(inst, new Instance(inst.kind, null, NOWHERE), { handle: inst.handle, portals: inst.portals });\n", '', 'review', 'a late call on the handle'],
  'every handle is kept': [RENDERER, '      byHandle.set(inst.handle, inst);\n', '      byHandle.set(inst.handle, inst);\n      (globalThis.everyHandle ??= []).push(inst.handle);\n', 'review', 'a late call on the handle'],
  'a root that is closed keeps its component': [RENDERER, 'this._element = this._win', 'this._win', 'review', 'a root that is closed'],
  'what goes from a window that waits is not taken out again': [RENDERER, '  if (home.broken) goes(inst);\n', '', 'repair', 'a node that was put nowhere'],
  'nor what a repair took out': [RENDERER, '  goes(inst);\n  eachIn', '  eachIn', 'repair', 'a node that was put nowhere'],
  'nor what it was to empty the window of': [RENDERER, '[...home.emptied, ...home.gone]', 'home.gone', 'repair', 'a node that was put nowhere'],
  'a repair without end': [RENDERER, '  if (batch > inst.whole || !inst.again) {', '  if (true) {', 'repair', 'a text is lost twice, named'],
  'a broken one is not tried again': [RENDERER, '      if (top === null) return;', '      return;', 'repair', 'one that stays is lost twice, named'],
  'a loss without a node repairs nothing': [RENDERER, '    if (batch > home.remade) {\n      makeGood(home);', '    if (batch > home.remade) {', 'repair', 'nobody can say what was lost'],
  'every window is made anew for it': [RENDERER, 'if (home.sent < batch || batch', 'if (batch', 'repair', 'a window that had no op in that batch'],
  'only the last batch of a window counts': [RENDERER, 'if (home.sent < batch ||', 'if (home.sent !== batch ||', 'repair', 'the app goes on for three turns before it hears of the loss, nameless'],
  'a window is made anew without end': [RENDERER, 'if (batch > home.remade)', 'if (true)', 'repair', 'and is lost again'],
  'nor is it tried again': [RENDERER, '    if (homeOf(inst).broken) makeGood(homeOf(inst));\n', '', 'repair', 'and is lost again'],
  'what nobody knows of stays there': [RENDERER, '  seam.empty(home.id, home.emptied);\n', '  for (const id of home.emptied) seam.remove(id);\n', 'repair', 'a removal is lost, named'],
  'a node that is in no other stays there': [RENDERER, '  seam.empty(home.id, home.emptied);\n', '  seam.empty(home.id, []);\n', 'repair', 'props, creates, inserts, moves and removes: each op is lost, nameless'],
  'a lost removal is forgotten': [SEAM, "error.Unreadable !== undefined && !ABOUT_NO_NODE.has(name)", 'false', 'repair', 'a removal is lost, named'],
  'the first in a slot for one view shows, hidden or not': [RENDERER, '      if (count > 0) for (const one of here) if (one.hidden) seam.place(owner.node.id, name, one.node, null);\n', '', 'review', 'Suspense in a slot'],
  'the last one shown keeps what had the keyboard': [RENDERER, 'focused = { id, batch: number }', 'focused = { id, props: inst.props, batch: number }', 'review', 'a root that is closed'],
  'what comes back stays behind the others': [RENDERER, '  if (inst.kind !== SLOT) crowd(inst);\n', '', 'review', 'of several Activities'],
  'what may be hidden counts at once': [RENDERER, '(inst) => !inst.hidden && !inst.mayGo;', '(inst) => !inst.hidden;', 'review', 'Activity in a slot'],
  'several in a slot for one, and nobody says so': [RENDERER, '      if (count > 1) seam.report(', '      if (false) seam.report(', 'review', 'several that are not hidden'],
  'a closed root keeps what it had': [RENDERER, '    this._element = this._win = this._fiber = this._container = null;\n', '', 'review', 'a root that is closed'],
  'a commit that is under way is sent': [SEAM, '  if (within && outsider?.busy()) return schedule();\n', '', 'review', 'a commit that fails half-way'],
  'a toast in a commit sends it': [SEAM, '  if (outsider?.busy()) return emitApart(op);\n', '', 'review', 'a commit that fails half-way'],
  'a text takes elements': [RENDERER, "  if (around === '' || around === SLOT || kind === SLOT || seam.slots(around).main !== null) return;", '  return;', 'review', 'an element in a Text'],
  'a closure of each render is kept': [RENDERER, '    inst.props = props;\n    if (kind !== SLOT) dirty.add(inst);', '    inst.props = props;\n    (inst.every ??= []).push(props.onInvoke);\n    if (kind !== SLOT) dirty.add(inst);', 'traces', 'R8: 70,000 renders'],
  'a grid is told of a Clear only where it has a ref at first': [SEAM, 'return tellsHandle(ui.CellGrid(props));', 'return ui.CellGrid(props);', 'cells', 'Clear where the app has no onClear'],
  'a grid without a handler takes keys': [SEAM, 'return tellsHandle(ui.CellGrid(props));', "return tellsHandle(new Component(specOf(kind), props, []));", 'cells', 'it takes keys while'],
  'a grid is another one with its first onInput': [SEAM, "(view.spec.name === 'CellGrid' && m.view.spec === view.spec) || patchable(m, view)", 'patchable(m, view)', 'cells', 'it takes keys while'],
  'a drawing ends where its grid is made anew': [CELLS, 'if (!handle._stays) draw = null;', 'draw = null;', 'cells', 'a grid that is made anew'],
  'a grid of a fixed size that is made anew says nothing': [CELLS, 'if (shown && handle._stays) emptied(m);', '', 'cells', 'a grid of a fixed size'],
  'every grid is kept': [CELLS, '  handle._end = () => {\n', '  handle._end = () => {\n    (globalThis.everyGrid ??= []).push({ ...handle });\n', 'cells', '4,800 grids'],
  'the handle of a grid that is gone keeps what is written': [CELLS, '    _end.call(handle);\n    edits = [];\n    draw = null;', '    _end.call(handle);', 'cells', 'a late write through'],
  'a signal is read once': [INDEX, '  return useSyncExternalStore(subscribe, () => signal.peek());', '  return signal.peek();', 'package', 'useSignal follows'],
};

const packages = fileURLToPath(new URL('../../', import.meta.url));
const target = join(packages, '../target/debug');
const env = {
  ...process.env,
  ALUMINIUM_NODE_ADDON: process.env.ALUMINIUM_NODE_ADDON ?? join(target, { darwin: 'libaluminium_node.dylib', win32: 'aluminium_node.dll' }[process.platform] ?? 'libaluminium_node.so'),
};
const dir = mkdtempSync(join(realpathSync(tmpdir()), 'react-mutants-'));

/** A copy of the packages, with their own `@able.online/aluminium`; npm's others are linked. */
function copy(name) {
  const to = join(dir, name);
  for (const p of ['aluminium-ts', 'aluminium-node', 'aluminium-bun', 'aluminium-react']) {
    cpSync(join(packages, p), join(to, p), { recursive: true, filter: (from) => !/[\\/](node_modules|npm|dist)$/.test(from) });
  }
  cpSync(join(packages, 'aluminium-react/node_modules'), join(to, 'aluminium-react/node_modules'), { recursive: true, filter: (from) => !/[\\/]node_modules[\\/](@able\.online|typescript|@typescript)$/.test(from) });
  mkdirSync(join(to, 'aluminium-react/node_modules/@able.online'));
  symlinkSync(join(to, 'aluminium-ts'), join(to, 'aluminium-react/node_modules/@able.online/aluminium'), 'junction');
  return to;
}
const run = (at, file, words) =>
  new Promise((done) => {
    const child = spawn(process.execPath, [join(at, `aluminium-react/test/${file}.test.mjs`), ...(words ? [words] : [])], { env });
    let said = '';
    for (const out of [child.stdout, child.stderr]) out.setEncoding('utf8').on('data', (text) => (said += text));
    const late = setTimeout(() => child.kill(), 90_000);
    child.on('close', (code) => {
      clearTimeout(late);
      const [, passed, failed] = /^\w+: (\d+) passed, (\d+) failed$/m.exec(said) ?? [0, 0, 0];
      done({ code, passed: +passed, failed: +failed, why: /^FAIL [^\n]*\n([^\n]*)/m.exec(said)?.[1] ?? said.trim().split('\n').at(-1) });
    });
  });

const words = process.argv.slice(2).join(' ');
const queue = Object.entries(mutants).filter(([name]) => name.includes(words));
if (queue.length === 0) throw new Error(`no fault here has "${words}" in its name`);
let bad = 0;
async function worker(_, n) {
  const at = copy(`copy${n}`);
  for (let next; (next = queue.shift()); ) {
    const [name, [file, from, to, test, which]] = next;
    const path = join(at, file);
    const text = readFileSync(path, 'utf8');
    if (text.split(from).length !== 2) {
      bad++;
      console.log(`NO PLACE   ${name}: its text is there ${text.split(from).length - 1} times`);
      continue;
    }
    const clean = await run(at, test, which);
    writeFileSync(path, text.replace(from, () => to));
    const broken = await run(at, test, which);
    writeFileSync(path, text);
    const found = clean.code === 0 && clean.passed > 0 && broken.code !== 0;
    if (!found) bad++;
    console.log(`${found ? 'found     ' : 'NOT FOUND '} ${name}: ${test}, "${which}": ${clean.passed} pass without it, ${broken.failed} fail with it. ${String(broken.why).slice(0, 110)}`);
  }
}
try {
  await Promise.all(Array.from({ length: 4 }, worker));
} finally {
  rmSync(dir, { recursive: true, force: true });
}
console.log(bad === 0 ? 'every fault was found' : `${bad} not found`);
process.exitCode = bad === 0 ? 0 : 1;
