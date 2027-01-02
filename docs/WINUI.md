# WinUI's runtime beside your app

> **State.** This is the packaging of an optional WinUI 3 backend for
> Windows. The backend itself is a [preview](#the-backend-a-preview): the npm
> packages for Node and Bun have it, for apps that ask for it, and no published
> crate does. Staging the runtime changes nothing in how an app looks.
> Windows apps draw Fluent over Win32, with nothing to ship.

WinUI 3 is not a part of Windows. Its files, the Windows App SDK's runtime,
have to be installed on the user's computer or lie beside the program.
Aluminium takes the second way: your app's build fetches them from
nuget.org and puts them beside your program, and your users install nothing.

Nothing of Microsoft's is in Aluminium's repository, crates or npm
packages. An app that does not ask for WinUI downloads nothing and gets no
file.

## Where the files come from

From two packages on nuget.org, each at one version and checked by its
SHA-512, and every file by its SHA-256:

| Package | Bytes | What of it |
|---|---|---|
| `Microsoft.WindowsAppSDK.Runtime` 2.7.2 | 172,694,115 | the runtime that Microsoft installs on a computer that shares it, for your processor; without its machine learning and widgets |
| `Microsoft.Web.WebView2` 1.0.3719.77 | 8,971,244 | `Microsoft.Web.WebView2.Core.dll`, which WinUI names |

They are fetched once for each version and kept unpacked, about 160 MB.

## Turn it on

**A Rust app**, in `build.rs`:

```rust
fn main() {
    aluminium_winui_setup::Setup::new()
        .accept_microsoft_licence() // read "What you owe" below first
        .manifest("app.manifest")   // your own, if you have one
        .run();
}
```

```toml
[build-dependencies]
aluminium-winui-setup = "0.1"
```

Build with `RUSTFLAGS=-Ctarget-feature=+crt-static`, so that your program
needs no installed Visual C++ runtime either; without it the build warns.
The files are then beside the program in `target/<profile>/`, and
`winui-files.txt` there lists them, after a first line that says which
version they are. **Ship your program with every file on
that list**, in the same folders.

`target/<profile>/` is shared by every app of a workspace, so a build script
always stages the whole runtime, in all languages, and no app can take from
another of the same version of Aluminium. When two apps of a workspace have
different versions, the folder has the files of the one that was built last,
and the build warns with both versions: move both to one. When a staged file is missing or was changed, the next build brings
it back. The files are not cargo's: `cargo clean -p your-app` leaves them
there, which harms nothing, and a whole `cargo clean` removes them. A file is only
ever replaced or deleted when it has the runtime's own bytes or is on the
list; every other file in the folder is your app's.

**To choose the languages, or to have the app in a folder that holds nothing
else,** stage the finished program into a folder of its own. That is also the
folder to make an installer from:

```sh
alu winui stage dist --program target/release/app.exe --languages de-DE --accept-microsoft-licence
```

or, from a Rust program of yours that prepares the release,

```rust
Setup::new()
    .accept_microsoft_licence()
    .languages(Languages::Only(vec!["de-DE".into()]))
    .program("target/release/app.exe")
    .stage("dist".as_ref(), Arch::X64)?;
```

On targets other than Windows, `run()` does nothing.

| Default | To change it |
|---|---|
| WinUI's own texts in all 86 languages | in a folder of the app's own, `.languages(Languages::Only(vec!["de-DE".into()]))`; English is always there |
| a manifest with WinUI's classes, Windows 10, common controls 6 and scaling for each monitor | `.manifest(file)`: your settings stay, and only what you do not mention is added. What cannot go together with WinUI is an error, [below](#when-it-does-not-work) |
| packages kept in `%LOCALAPPDATA%\aluminium\winui` | `.cache(folder)` or `ALUMINIUM_WINUI_CACHE` |
| the files go where cargo puts your programs, `target/<profile>/` | `.programs(folder)`, needed where cargo's `build.build-dir` is elsewhere |
| an error ends the build | `.try_run()` returns it |

**A TypeScript app under `alu`:**

```sh
alu winui stage dist --accept-microsoft-licence
```

fills `dist` with the runtime and a copy of `alu.exe` that has WinUI's
classes in its manifest. `--languages de-DE,fr-FR` limits the texts,
`--arch` names the processor, and `--program app.exe` stages another program
in place of `alu.exe`. The copy is a changed file: sign it after staging.
`dist\alu.exe winui check` says whether all is there.

**A TypeScript app under Node or Bun** (a preview, as [the backend](#the-backend-a-preview)
is): with `windows.winui`, or `--winui` for the command.

```js
import { run } from '@able.online/aluminium-node';

process.exitCode = await run('app.ts', { windows: { winui: true } });
```

```sh
npx --no-install alu-node winui stage --accept-microsoft-licence   # once; read "What you owe" first
npx --no-install alu-node run app.ts --winui
```

(`bunx --no-install alu-bun` in the same way.) The first command puts the runtime into
`winui/win32-x64` beside your `package.json`. **Ship that folder whole with your
app.** It fetches what this computer has not got, 182 MB once for each version,
says so before it starts, and shows how far it is. No package of ours runs it for
you when it is installed.

`winui stage <folder>` fills another folder, `--arch arm64` is for another
processor, and `--languages de-DE,fr-FR` limits WinUI's own texts. If there is no
folder `winui` yet, the command makes it with a `.gitignore`, so that the runtime
does not get into your repository; a folder that is there stays as you have it.
npm goes by that file too: if your app is itself an npm package, `npm pack` leaves
the runtime out, even with `winui` under `files`. Put an empty `.npmignore` beside
the `.gitignore` and it is in; `npm pack --dry-run` lists what is.
The command runs on Windows only: for a release that is made elsewhere, run it in
a Windows job of your CI and copy the folder.

Nothing changes in `node.exe` or `bun.exe`, in Windows or in the process's
environment, and nothing is installed. The setting has no effect on macOS and
Linux, and none on a run without windows (`headless`).

| | |
|---|---|
| Where the runtime is | `winui/win32-x64` or `winui/win32-arm64` beside the nearest `package.json` at or above your app's file. In an app that is packed into one program, first beside that program |
| Somewhere else | `winui: { runtime: 'C:/app/winui' }`, a path or a `file:` URL, or `--winui=<folder>`. A relative path is taken from the process's current directory, not from your app's file. It is not an address to download from |
| Which Bun | 1.4 or later; the normal look runs from 1.3.4 on, on Windows for arm64 from 1.4 on too. WinUI has to end before the process does, and older versions do not say when that is |
| Which Node | as for the normal look |

If a file is missing, or Bun is too old, the app does not start: nothing of
WinUI is loaded, the message names the file, or the places that were looked in,
and the exit code is 1. There is no silent change to the other look.

WinUI starts with the first such run, stays up between the runs of a process,
and is ended in the process's `exit` event, on the thread that has the windows.
Until then your app's exit code is not touched. What that means for the end:

- `process.exit()` in the app's code closes its windows, an open dialog too, and
  the event comes after that. In your program's own code, after a run, it does too.
- The end of WinUI takes milliseconds. If it takes more than five seconds, the
  process ends all the same with its exit code, and says so on stderr.
- A process that is killed, or ended by Ctrl+C with no handler of yours, has no
  `exit` event. Then nothing is ended in order, as without WinUI.
- Do not remove the process's `exit` listeners: the exit code is yours only when
  ours has run.

## Before WinUI starts

`aluminium_winui_setup::check()` (with `default-features = false`, it has no
dependencies) finds a runtime that was not shipped whole. It looks at names
and sizes: every DLL, `resources.pri` and the other files XAML reads, and
WinUI's texts in English and in every language on `winui-files.txt`. It also
asks Windows whether the program's manifest has the class
`Microsoft.UI.Xaml.Application`. Its error names the file:

> the WinUI runtime is not complete: C:\app\CoreMessagingXP.dll is missing. …

It loads no DLL and starts nothing. So it does **not** find a file of the
right size with wrong bytes, or a manifest that is wrong about another class,
it does not look at the licences, and it is no promise that WinUI starts.
The bytes are checked when they are staged: every file, `resources.pri` too,
against its SHA-256 in Aluminium.

## The backend: a preview

`crates/aluminium-winui` puts WinUI's controls into Aluminium's own windows.
The windows, their menus, toolbars and dialogs stay the ones of the Win32
backend. The crate is not published. The libraries for Node and Bun have it, and use it only for
an app that [asks for it](#turn-it-on). A Rust app asks for it by name, in a
checkout of the repository:

```rust
App::new().window(window).run_with(WinUiBackend::new().in_shell())
```

**What it has:** `Text`, `Button`, `Checkbox`, `Switch`, `RadioGroup`, `Slider`,
`Select`, `ProgressBar`, `Image`, `TextInput`, `TextArea`, `SecureInput`,
`NumberInput`, `DatePicker` as a calendar in the page, `LogView`, `CellGrid`, `WebView`,
`Scroll`, `Divider`, `Surface` (a background, a border, round corners, a shadow, a click of
its own) and `Shape`, with rows and columns around them.
They take the pointer, the keyboard and UI Automation, and do
nothing for any of them while a dialog blocks their window. An input that still
waits for its turn when the app asks for the dialog is not told either. A dialog
that is drawn in the window (`show_modal_overlay`) closes off what is behind it in
the same way, the window's toolbar too.

**Native or drawn.** `ControlStyle::Auto` gives WinUI's own controls, and
`ControlStyle::Themed` those that Aluminium draws. A `DatePicker` or a
`DateTimePicker` with `DatePickerStyle::Calendar` is WinUI's calendar, unless you ask
it for what WinUI's has not got: week numbers, days of your own that cannot be chosen,
another language or first day of the week than the user's. Then Aluminium draws it.
The fields for a date or a time are always drawn, and that is our choice: ours can be
typed in and show seconds, WinUI's cannot and do not. Colour pickers are drawn too:
WinUI's own is not used yet. A `SplitView` has its panes and the line
between them, which the user cannot drag.

A `Table`, and a `List` that builds only its visible rows, are drawn by Aluminium from
WinUI's parts and with its list colours. With another theme, `ControlStyle::Themed` or
table colours of your own they have those.

**What is different, and stays so for now:**

- `ControlSize` has no effect: controls have WinUI's own size.
- A surface's `Material` has no effect: its background is all there is.
- `figures` has no effect on the text in a native text field. On a button it has.
- Screen readers are not told which list a drawn row belongs to, nor that a
  `Text`, a `RadioGroup`, a `ProgressBar` or an `Image` is selected (`a11y_selected`).
- A drawn slider tells screen readers its value and limits, but not its step: what
  they hear of is a hundredth of the range. A program that goes by that may not
  move a slider with larger steps. The arrow keys go by the real step.
- While a finger or a button holds a surface, no other surface in the window can be
  pressed. One of WinUI's own controls still can, with a second finger.
- While a menu of the window is open, WinUI's own controls still light up under the
  pointer, and the wheel still scrolls a web page. It turns nothing else then. A press
  closes the menu and does what it does without one, as with the controls of Win32.
- A finger that starts on a control in a table's cell does not scroll the table, as with
  the table of Win32. Screen readers are not told which way a column is sorted.
- A table scrolls sideways to a `TextInput` or a `SecureInput` in a cell that gets the
  focus, not to a `TextArea` or a `NumberInput`.
- A calendar takes 300 x 352 points and never less: a smaller width that your app asks
  for has no effect. Where there is less room, it is cut at the right and at the bottom.
- A calendar shows the years 1 to 9999, in the Gregorian calendar.
- In a language that is read from right to left a calendar's days run that way, though
  the rest of the window does not.
- Enter on a closed `Select` opens it and does not reach the window's default
  button. That is WinUI's way.
- After your app writes a text into a `SecureInput` that the user is in, the caret is
  at the start.
- No input method works in a `SecureInput`, as on the other platforms. If one cannot
  be kept out, the field takes no typed text and says so by name on stderr. This
  was tried with text contexts of our tests' own, and not yet with a real input method.
- Scroll bars always lie over the content, in a `Scroll` and in a `TextArea`, also
  with `ScrollBars::Classic`: `Capabilities::honours_scroll_bars` says so. A
  `TextArea` follows a change of its `scroll_bars`, which shows the same bar.
- A disabled `TextArea` cannot be scrolled, as on the rest of Windows.
- Text has the size that Windows' text size setting has when the app starts. A change
  shows after the next start.
- A `LogView` is drawn by Aluminium, in the looks of a WinUI text field. Its text can be
  selected with the mouse, a pen or the keyboard, not with a finger, which scrolls it.
  Screen readers read all of it. They hear that the text changed, and read a new line
  only when asked to.
- In a `LogView` characters of scripts that are joined or read from right to left may
  take another width than is counted for them: such a line can end early in its row or
  be cut at the edge.
- A `CellGrid` is drawn by Aluminium, with the same cells as on Win32. A finger scrolls
  it, and neither selects in it nor reaches the program inside. Screen readers read all
  of its text, the history too.
- Input methods write into a `CellGrid`. This was tried with one of our tests' own, and
  not yet with a real one.
- A `WebView` follows the same rules as on Win32, with the same WebView2 runtime. Here
  the page is a part of the window's content: other widgets can lie over it, and a
  `Scroll` or round corners cut it.
- While a page has the keyboard, what one types and edits with goes to the page, and
  so do Space and Return. Other keys are first your app's shortcuts and the menu bar's,
  as on Win32. Alt alone goes to the menu bar too, which on Win32 it does not.
  A command picked in the Edit menu is the page's too: the page sees one `keydown`
  with an empty `key` and `code`, and then its own `copy`, `cut` or `paste`.
- A screen reader finds what is in a page after the window's other widgets. At the page's
  own place is an empty element with the name that your app gives it. It is told of the
  focus in a page; a program that asks where the focus is gets the window's content.
- End your app with a quit, not with `std::process::exit`: WinUI has to end
  before the program does, or the program's exit code may be another.
- A press in the first fifth of a second after a window opens may not be heard, as a
  program can send it. A person who waits to see the window does not meet this.
- A key that comes in the same instant as the click into a text field, as a
  program can send it, may go to the field that had the focus before, or be
  lost. So let a program that types wait until the field has the focus, above
  all before a password. A person's keys come later.
- An image file that is written again shows when its source is set again, if
  its date or its size is another.
- A label that is cut in the middle has its whole text as its name for screen
  readers. One that reads by the text pattern gets the shortened text.
- Nothing here has run on Windows 10, on an arm64 computer or under a screen
  reader. The tests use UI Automation, as screen readers do, on GitHub's x64
  runners.

## What it adds to your app

Windows App SDK 2.7.2, as staged on CI's Windows runners:

| | Files | Bytes |
|---|---|---|
| x64, all languages | 209 | 58,113,041 |
| arm64, all languages | 209 | 65,877,075 |
| x64, English only | 39 | 54,616,655 |

Your program is not counted, but a program that `alu winui stage` copies is a line on
the list, as in the last row. 27 of the files are DLLs, and nearly all of the
size is theirs, so leaving languages out saves little. `alu.exe` itself grew
by 459 KB for `alu winui`.

Microsoft's own build of the same components places a few files more; the
list of [differences](../crates/aluminium-winui-setup/tests/reference/differences.txt)
gives the reason for each file by its name. CI compares the two: files by
SHA-256, and what the manifests and `resources.pri` say, value by value.

`resources.pri` holds XAML's styles, texts and pictures in one index.
Without it WinUI does not start. It is the one of Microsoft's shared runtime,
unchanged. Microsoft's build for a single app makes one of its own, from the
three other `.pri` files; it ships those too, and so does the stage.

## What you owe under Microsoft's licence

The files are Microsoft's, and **your app** distributes them. These are the
clauses that say what that means, from the
[licence](https://www.nuget.org/packages/Microsoft.WindowsAppSDK.Runtime/2.7.2/License)
that comes with the Windows App SDK's runtime package and is staged as
`WindowsAppSDK-license.txt`. WebView2's package has its own, see below.
This is our reading and no legal advice. `accept_microsoft_licence()` is a
stop sign, no more: calling it does not fulfil any of this for you.

| Clause | What it says | What follows |
|---|---|---|
| §1a | "you may install and use any number of copies of the software to develop and test your applications, solely for use on Windows" | For Windows apps only. We read it as leaving room to build on a Mac or on Linux for Windows; ask a lawyer if you depend on that. |
| §3a.i | "Any files that are binplaced with your application by the WindowsAppSDK NuGet package are, by definition, permitted to be redistributed. This applies to both framework package dependent and self-contained deployments." | You may ship the files the package places with an app. That is why the stage is compared with Microsoft's own build. |
| §3a.iii | "You may permit distributors of your applications to copy and distribute any of this distributable code you elect to distribute with your applications." | A store or a mirror may carry them as part of your app. |
| §3b.i | you must "add significant primary functionality to it in your applications" | Your duty. Do not ship the runtime by itself. |
| §3b.ii | you must "require distributors and external end users to agree to terms that protect it and Microsoft at least as much as this agreement" | Your duty: your app needs licence terms of its own that do so. |
| §3b.iii | you must "indemnify, defend, and hold harmless Microsoft from any claims, including attorneys' fees, related to the distribution or use of your applications, except to the extent that any claim is based solely on the unmodified distributable code" | Your duty, with that limit. |
| §3c.i | you may not "use Microsoft's trademarks or trade dress in your application in any way that suggests your application comes from or is endorsed by Microsoft" | You may say that your app uses WinUI, and not suggest that it is Microsoft's. |
| §3c.ii | you may not "modify or distribute the source code of any distributable code so that any part of it becomes subject to any license that requires that the distributable code, any other part of the software, or any of Microsoft's other intellectual property be disclosed or distributed in source code form, or that others have the right to modify it" | It is about the source code of Microsoft's files. Whether a copyleft licence for your app is compatible is a question for you; we do not answer it. |
| §4c | you may not "remove, minimize, block, or modify any notices of Microsoft or its suppliers in the software" | Ship the four licence and notice files that are staged, unchanged. |
| §4e | you may not "provide the software as a stand-alone offering for others to use" | As §3b.i. |

WebView2's part (`Microsoft.Web.WebView2.Core.dll`) has a licence of its
own, `WebView2-license.txt`.

**Updates are yours to ship.** Windows Update does not touch files beside an
app. When Microsoft fixes something in them, your users get it with your
next version. One version of Aluminium has one version of the runtime, and
we move it within two weeks of a patch. Microsoft services 2.x until
2027-04-29.

## Building on another system

The runtime's files can be staged on a Mac or on Linux: `run()` and `.stage()`
need `curl` and `tar` (`unzip` on Linux) there, and no Windows SDK. Adding
WinUI's classes to a finished program, `.program(file)` and `alu winui stage`,
runs on Windows only.

Cross-building also needs a linker that embeds manifests for an `-msvc`
target. We test builds on Windows only.

## When it does not work

| Message | What to do |
|---|---|
| cannot download the WinUI runtime from … | Connect to the network, or put the package at the place the message names: a file put there by hand is checked in the same way |
| … is not the package this version of Aluminium was tested with | The bytes are not those of the pin. Nothing was unpacked. A proxy that changes downloads does this |
| … is not the file this version of Aluminium was tested with, though its package was just fetched | Something on the computer changes or deletes files as they are unpacked; a virus scanner may |
| WinUI's classes cannot be added to … | The message says why: the manifest is not UTF-8 or not well-formed, asks for other common controls, names versions of Windows without Windows 10, or gives one of WinUI's classes to another DLL. Change the manifest |
| … cannot be staged | The message says why: the program is for another processor, or it has a manifest already and `.manifest()` names another |
| … is in the way of the WinUI runtime | A file has a name the runtime needs, often `resources.pri`, and neither the runtime's bytes nor a place on the list. It is left as it is. WinUI reads one `resources.pri` beside a program: give up your own or stage elsewhere |
| … is in use: close … | A program runs from that folder. Close it and stage again. Usually nothing was changed yet; if some files were, the next run completes it. The list is written last |
| this target is not supported | Build for `x86_64-pc-windows-msvc` or `aarch64-pc-windows-msvc` |

## What is tested, and what is not

On GitHub's Windows runners, with 2.7.2:

| | x64: Windows Server 2025, build 26100 | arm64: Windows 11, build 26200 |
|---|---|---|
| The stage against MSBuild's output: files, resources, manifest | the same but for the listed differences | the same but for the listed differences |
| A program in a folder of its own, network off: shows a window, gets a typed character, loads modules from its folder and Windows' only | yes | yes |
| A DLL or `resources.pri` missing: our error with its name, exit code 3 | yes | yes |
| No Windows App Runtime installed | yes, but for Windows' own copies (CBS) of 1.6 and 1.8 | **no**: the image's App Installer needs 2.7.2, and Windows does not remove it. The program loaded nothing from there |
| `alu winui stage`, and the staged `alu.exe` | yes | not run |

None of the runtime's DLLs asks for Visual C++'s runtime, only for the
universal C runtime that is a part of Windows, and the program loaded no
`VCRUNTIME140.dll` or `MSVCP140.dll`.

Two limits for arm64:

- No launch has shown a computer without an installed runtime, as the table
  says: 2.7.2 was installed on the image.
- CI launches x64 only, whenever these files change. Of arm64 it compares the
  files. The arm64 launches in the table were
  made outside CI's own runs, before this was merged.

**Not tested:** Windows 10, and Windows 11 22H2. Microsoft supports the SDK
from Windows 10 1809; we have run nothing older than the runners above. Nor
have we tested a computer that never had a Visual C++ runtime or a Windows
SDK (the runners have both), an app in an MSIX package, or 32-bit Windows.

## Moving the pin

For Aluminium's own maintainers. `winui-pin.yml` compares the pin with
nuget.org every week and only reports.

1. `crates/aluminium-winui-setup/pin/packages.txt`: the new versions, with
   WebView2 at the version WinUI's package names, and the bytes
   and the SHA-512 of each package. nuget.org has it in base64 as `packageHash` in the catalogue;
   compute it from the download too, and compare.
2. In `crates/aluminium-winui-launch/pin`, a tool outside the workspace, on any
   system: `cargo run -- lists` writes the sizes and SHA-256 of every file into
   `pin/files.txt` and `pin/sha256.txt`, and the languages the packages have.
   Which other files there are is a decision: add or delete their lines by
   hand first. So is that a package has no list of classes (`-` in
   `packages.txt`). `cargo run -- bindings` writes the launch program's
   bindings. `cargo run -p aluminium-winui-sdk -- bindings`, and `manifest`,
   write the preview's.
3. CI's "WinUI packaging" job compares the stage with MSBuild's output and
   fails for every difference that
   `crates/aluminium-winui-setup/tests/reference/differences.txt` does not
   explain, `resources.pri` included. Explain it there by its full name, or
   change the stage. It runs x64; run `winui-launch.ps1` on an arm64 runner
   too before you say that arm64 works.
