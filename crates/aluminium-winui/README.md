# aluminium-winui

A WinUI 3 backend for Aluminium, in the making. It is not published, nothing
depends on it, and no app should ship with it. Windows apps run on
`aluminium-windows`.

There are two in here:

- **The preview** (`src/content/`, `src/kinds/`), with
  `WinUiBackend::new().in_shell()`: WinUI's controls in the windows of
  `aluminium-windows`, with its menus, toolbars and dialogs. It becomes the
  backend. What it has and what is still missing is in `docs/WINUI.md`.
- **The proof** (`src/xaml/app.rs`), with `WinUiBackend::new()`: windows of its
  own, with labels, buttons, text fields, checkboxes, plain lists, a menu bar
  and alerts. It goes when the preview has all of that.

Both end with an error that names what they meet and have not got.

## How it works

- WinUI runs in a window and a message loop of ours: a
  `DesktopWindowXamlSource` (an island) in a Win32 window. There is no
  `Microsoft.UI.Xaml.Window`, no `Application.Start` and no XAML file.
  (`src/xaml/host.rs`)
- `src/bindings.rs` is generated from Microsoft's metadata by `windows-bindgen`
  for the names in `filter.txt`, and is committed: building needs no network.
- The runtime's files go beside the program. Nothing is installed or
  registered: the program's manifest (`runtime/app.manifest`, generated too)
  tells Windows which file has which class. A program whose manifest is not
  ours names the runtime's folder instead (`src/xaml/activation.rs`).

- A thread has one dispatcher queue for its whole life, and WinUI stays on it
  between two apps. `Runtime::end` ends both.
- XAML's handlers only leave events for the loop. The core, and with it the
  app's code, runs from the loop, never inside a call of XAML's.
- `WinUiBackend::prepare` starts WinUI before anything of the app runs, so a
  program can take another backend when it does not start
  (`examples/fallback.rs`).
- A class of ours that derives from a XAML class is made with
  `xaml::compose::composed`, which hands out the base: `windows-core` keeps it
  to itself.

## The tool

`aluminium-winui-sdk` fetches four packages of the Windows App SDK from
nuget.org, at one version and checked against their SHA-256, into
`target/winui-sdk`. Nothing of them is committed.

```sh
cargo run -p aluminium-winui-sdk -- bindings   # after a change to filter.txt
cargo run -p aluminium-winui-sdk -- manifest   # with a new version of the SDK
cargo run -p aluminium-winui-sdk -- stage <folder> x64 en-us
```

`stage` puts the runtime's files into a folder, and makes `resources.pri` from
their resource indexes, for which it needs the Windows SDK's `makepri.exe`:
XAML does not start without it. Copy the program there and give
it the manifest: embedded (`mt.exe -manifest runtime/app.manifest
-outputresource:app.exe;1`) or beside it as `app.exe.manifest`.

The files are Microsoft's, under the licence `stage` puts beside them: an app
may ship them as part of itself.

## The examples

- `content_probe`: the preview, one case per call, with real input and UI
  Automation. `kinds_probe`: its kinds in a window of the probe's.
- `proof_winui`, `proof_win32`: one app on the proof's backend and on today's.
- `fallback`: today's backend on a thread where WinUI did not start.

The probes move the pointer and type: run them on a machine nobody is using.

How the proof's shell and content talked is in `TRACE.md`, shipping in
`PACKAGING.md`, and what WinUI's controls need in `KINDS.md`.
