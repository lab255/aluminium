# aluminium-windows

The Win32 backend for Aluminium: native windows and common controls. See
the crate documentation (`src/lib.rs`) for how it maps the protocol onto
Win32.

## Visual styles (comctl32 v6)

Modern-looking controls come from version 6 of the common controls
library. Windows only loads it for a module that asks for it through an
activation context, and the usual way to ask is an application manifest.

**Applications need no manifest.** When the backend starts it creates an
activation context for the comctl32 v6 assembly itself (from the manifest
Windows ships as resource 124 of `shell32.dll`, or, failing that, from a
small manifest file it writes to `%TEMP%`), activates it on the UI thread,
and loads comctl32 through it. Every control the backend creates then uses
visual styles, and `Win32TestDriver::comctl32_version` reports `(6, x)`.
The activation is per thread and shared: several backend sessions on one
thread (test drivers, say) use the same activation, which is undone when
the last of them ends, in whatever order they end. A host that activates
contexts of its own on that thread must deactivate them before the
backend's last session ends.

### Optional: embed a manifest in your app

You may still embed a manifest in your executable, for example to declare
DPI awareness or a `supportedOS` list for other reasons. If it also
declares the comctl32 v6 dependency, the backend's own activation context
is redundant but harmless.

`app.manifest`:

```xml
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0" processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
```

Embed it with the [`embed-manifest`](https://crates.io/crates/embed-manifest)
crate's builder, or with the MSVC linker directly from your binary crate's
`build.rs`:

```rust
// build.rs (MSVC toolchains)
fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("app.manifest");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
        println!("cargo:rerun-if-changed=app.manifest");
    }
}
```

The backend sets per-monitor-v2 DPI awareness at startup as well, so the
`dpiAwareness` element is optional too.

## Testing

`Win32TestDriver` runs the real backend and implements the core's
`BackendTestDriver` (`pump`, `snapshot`, `perform`), reading state back from
the native controls. The native tests in `src/win32/tests.rs` use it; they
run with `cargo test -p aluminium-windows` on Windows. Those that compose with
an input method run in CI, or with `ALUMINIUM_TEST_COMPOSITION=1`: Windows then
keeps the place of its composition window in the user's registry.
