# WinUI inside a Node and a Bun that are not ours

A probe, no product code. The question: does an ordinary `node.exe` or
`bun.exe` show a WinUI window from a library of ours, with nothing written
beside the program and nothing changed in the process that Windows cannot
change back?

`src/probe.rs` is what is tried, `run.ps1` runs each host with each route in a
process of its own, `.github/workflows/winui-hosts.yml` does that on a GitHub
runner. Microsoft's runtime is staged there by `aluminium-winui-setup` and
stays there. The window, the loop and the bindings are the WinUI proof's.
