# WinUI's runtime beside your app

> **State.** This is the packaging of an optional WinUI 3 backend for
> Windows. The backend itself is not released: no Aluminium app draws with
> WinUI yet, and staging the runtime changes nothing in how an app looks.
> Windows apps draw Fluent over Win32, with nothing to ship.

WinUI 3 is not a part of Windows. Its files, the Windows App SDK's runtime,
have to be installed on the user's computer or lie beside the program.
Aluminium takes the second way: your app's build fetches them from
nuget.org and puts them beside your program, and your users install nothing.

Nothing of Microsoft's is in Aluminium's repository, crates or npm
packages. An app that does not ask for WinUI downloads nothing and gets no
file.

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
`winui-files.txt` there lists them. **Ship your program with every file on
that list**, in the same folders.

On targets other than Windows, `run()` does nothing.

| Default | To change it |
|---|---|
| WinUI's own texts in all 86 languages | `.languages(Languages::Only(vec!["de-DE".into()]))`; English is always there |
| a manifest with WinUI's classes, Windows 10, common controls 6 and scaling for each monitor | `.manifest(file)`: your settings stay, and only what you do not mention is added |
| packages kept in `%LOCALAPPDATA%\aluminium\winui` | `.cache(folder)` or `ALUMINIUM_WINUI_CACHE` |
| `resources.pri` made by the Windows SDK's `makepri.exe` | `.resources(file)`, [below](#building-on-another-system) |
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
`dist\alu.exe winui check` says whether all is there. Node and Bun are not
supported as hosts: their program files are not ours to change.

## Before WinUI starts

`aluminium_winui_setup::check()` (with `default-features = false`, it has no
dependencies) says whether every file of the runtime is beside the program,
with the size it should have, and whether the program's manifest names
WinUI's classes. It loads no DLL and starts nothing. Its error names the
file:

> the WinUI runtime is not complete: C:\app\CoreMessagingXP.dll is missing. …

It does not read the files, so it does not find one with the right size and
wrong bytes, and it is no promise that WinUI starts.

## What it adds to your app

Windows App SDK 2.7.2, as staged on CI's Windows runners:

| | Files | Bytes |
|---|---|---|
| x64, all languages | 209 | 57,774,055 |
| arm64, all languages | 209 | 65,538,047 |
| x64, English only | 39 | 54,277,661 |

Your program is not counted. 27 of the files are DLLs, and nearly all of the
size is theirs, so leaving languages out saves little. `alu.exe` itself grew
by 229 KB for `alu winui`.

Microsoft's own build of the same components places a few files more; the
list of [differences](../crates/aluminium-winui-setup/tests/reference/differences.txt)
gives the reason for each. CI compares the two, by hash.

`resources.pri` holds XAML's styles, texts and pictures in one index.
Without it WinUI does not start. The three other `.pri` files are its parts:
Microsoft's build ships them too, and so does the stage.

## What you owe under Microsoft's licence

The files are Microsoft's, and **your app** distributes them. These are the
clauses that say what that means, from the
[licence](https://www.nuget.org/packages/Microsoft.WindowsAppSDK.WinUI/2.7.2/License)
that comes with every package and is staged as `WindowsAppSDK-license.txt`.
This is our reading and no legal advice. `accept_microsoft_licence()` is a
stop sign, no more: calling it does not fulfil any of this for you.

| Clause | What it says | What follows |
|---|---|---|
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

Everything but one file can be made on a Mac or on Linux. `resources.pri`
comes from `makepri.exe`, a part of the Windows SDK that runs on Windows
only. Windows also has functions that write such files
(`MrmCreateResourceIndexer` and its family), and they too run on Windows
only. We know of no other writer for the format, and we do not write one.

There are two ways round it:

- **Make the file once on Windows** and give it to every other build with
  `.resources("resources.pri")`. For one version of the runtime it is always
  the same file, for x64 and arm64 alike: three builds on two kinds of
  runner made the same bytes (SHA-256 of 2.7.2's:
  `e0a43715d1ca0d8d357dd1f657dea5f0039b53140ac3a6aa86756aa99206c73e`).
  Give the file of the version you ship; the stage does not check it.
- **Take Microsoft's.** The package `Microsoft.WindowsAppSDK.Runtime` has
  the installed runtime as `.msix` files, which are zip archives, with a
  merged `resources.pri` in each. The one of 2.7.2 has the same values as
  ours, and WinUI starts with it on x64 and arm64. We do not fetch it by
  ourselves: the package is 173 MB, and it is less clear that clause §3a.i
  above covers a file taken out of it by hand.

Cross-building also needs a linker that embeds manifests for an `-msvc`
target. We test builds on Windows only.

## When it does not work

| Message | What to do |
|---|---|
| cannot download the WinUI runtime from … | Connect to the network, or put the package at the place the message names: a file put there by hand is checked in the same way |
| … is not the package this version of Aluminium was tested with | The bytes are not those of the pin. Nothing was unpacked. A proxy that changes downloads does this |
| resources.pri needs makepri.exe of the Windows SDK | Install the Windows 11 SDK with Visual Studio's installer |
| resources.pri … is made by a tool that runs on Windows only | Build on Windows, or see above |
| this target is not supported | Build for `x86_64-pc-windows-msvc` or `aarch64-pc-windows-msvc` |

## What is tested, and what is not

On GitHub's Windows runners, with 2.7.2:

| | x64: Windows Server 2025, build 26100 | arm64: Windows 11, build 26200 |
|---|---|---|
| The stage against MSBuild's output: files by hash, resources, manifest | the same but for the listed differences | the same but for the listed differences |
| A program in a folder of its own, network off: shows a window, gets a typed character, loads modules from its folder and Windows' only | yes | yes |
| A DLL or `resources.pri` missing: our error with its name, exit code 3 | yes | yes |
| No Windows App Runtime installed | yes, but for Windows' own copies (CBS) of 1.6 and 1.8 | **no**: the image's App Installer needs 2.7.2, and Windows does not remove it. The program loaded nothing from there |
| `alu winui stage`, and the staged `alu.exe` | yes | not run |

None of the runtime's DLLs asks for Visual C++'s runtime, only for the
universal C runtime that is a part of Windows, and the program loaded no
`VCRUNTIME140.dll` or `MSVCP140.dll`.
CI checks x64 whenever these files change, and arm64's files, without
launching them.

**Not tested:** Windows 10, and Windows 11 22H2. Microsoft supports the SDK
from Windows 10 1809; we have run nothing older than the runners above. Nor
have we tested a computer that never had a Visual C++ runtime or a Windows
SDK (the runners have both), an app in an MSIX package, or 32-bit Windows.

## Moving the pin

For Aluminium's own maintainers. `winui-pin.yml` compares the pin with
nuget.org every week and only reports.

1. `crates/aluminium-winui-setup/pin/packages.txt`: the new versions, with
   WebView2 at the version WinUI's package names, and the SHA-512 of each
   package. nuget.org has it in base64 as `packageHash` in the catalogue;
   compute it from the download too, and compare.
2. `pin/files.txt`: the sizes, and any file that came or went.
3. `cargo run -p aluminium-winui-launch --example bindings`.
4. CI's "WinUI packaging" job compares the stage with MSBuild's output and
   fails for every difference that
   `crates/aluminium-winui-setup/tests/reference/differences.txt` does not
   explain. Explain it there, or change the stage. It runs x64; run
   `winui-launch.ps1` on an arm64 runner too before you say that arm64 works.
