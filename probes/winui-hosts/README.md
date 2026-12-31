# WinUI inside a Node and a Bun that are not ours

A probe, no product code. **Yes, it works**: an ordinary, signed `node.exe`
(26.15.1) and `bun.exe` (1.5.0) show WinUI windows from a library of ours, on x64
and arm64, with the runtime 2.7.2 in a folder of its own. Nothing is written
beside the program, and `SetDefaultDllDirectories` is not called. A host program of
ours is not needed, so that route was not tried.

## What it takes

1. **An activation context** made from the manifest that `aluminium-winui-setup`
   writes, active on the UI thread while the app runs. Alone it is not enough:
   Windows finds the class, but looks for its DLL beside the program
   (`0x8007007E`). Full paths in the manifest (`loadFrom`), or an assembly in
   the runtime's folder, do not change that.
2. **Each DLL of the runtime loaded first, by its full path** (27 files; mostly 20
   to 40 ms the first time, 119 ms at most, and 1 ms or less after that).
3. **`Application.ResourceManagerRequested`** answered with the full path of
   `resources.pri`. Otherwise it is looked for beside the program. Microsoft's
   variable `MICROSOFT_WINDOWSAPPRUNTIME_BASE_DIRECTORY` does not help.
4. **WinUI stays up between two apps** in one process, and ends once, in the
   host's `exit` event. Ending it and starting it again on the same thread
   crashes (`0xc0000005` in Microsoft's DLLs). That is not the hosts' doing: a
   program of ours crashes in the same way.

## What was seen

Three apps one after the other in each process: a window, a typed letter, an
open drop-down and an open menu, both in windows of their own. sharp, which has
a DLL of its own, was loaded by a worker while the window was open, and other
native modules before and after. The host's own loop went on, and the exit code
was 0, also after `process.exit()` and when nobody ended WinUI.

After each app the DLL directory, the current folder, `PATH`, the activation
context and the thread's scaling were as before. What stays until the process
ends: the DLLs, and on the main thread its COM apartment and dispatcher queue.

All modules of the runtime came from our folder. On x64 this was also seen
on a runner where nobody had the runtime installed (run 52883122590); on arm64 it was
installed. One miss in all runs: on arm64, in our own program, the first typed
letter did not arrive once; the next two did.

## Not tried

Aluminium's backend itself (this is the proof's window and loop, with a few
controls), web views, input methods, Windows 10, Electron, and how the runtime's
folder gets to a user of an npm package. `aluminium_winui_setup::check()` looks beside
the program and would have to be told the folder.

## Files

`src/probe.rs` is what is tried, `run.ps1` runs each host with each route in a
process of its own, `.github/workflows/winui-hosts.yml` does that on GitHub's
runners. Microsoft's files stay there.
