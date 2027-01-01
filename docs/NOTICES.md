# Notices: what you pass on with an app

Aluminium is under the MIT licence. A program built with it has code of other
projects compiled in, and most of their licences ask that their text goes along
with the program: in an "About" window, or in a file beside it. This page says
what there is. It is our reading, and no legal advice.

| What | In which programs | Licence |
|---|---|---|
| Aluminium | all | MIT, [`LICENSE`](../LICENSE) |
| The Rust crates it uses, and the Rust standard library | all | mostly MIT or Apache-2.0; `deny.toml` has the list of licences that are allowed |
| Lucide icons, drawn where the system has none | all | ISC, and MIT for those from Feather: [`LICENSE-lucide.txt`](../crates/aluminium-core/src/view/icons/LICENSE-lucide.txt) |
| Microsoft's WebView2 loader | **all for Windows**, also without a web view | three clauses in the manner of BSD: [`LICENSE`](../packages/scripts/licenses/webview2-sdk-LICENSE.txt), [`NOTICE`](../packages/scripts/licenses/webview2-sdk-NOTICE.txt) |
| QuickJS-ng | `alu`, and programs with the crate `aluminium-js` | MIT |
| React, its reconciler and scheduler, and react-refresh | the same, unless they are built without the feature `react`; and apps with `@able.online/aluminium-react` | MIT: [`THIRD_PARTY_NOTICES.md`](../packages/aluminium-react/THIRD_PARTY_NOTICES.md) |
| Fonts that you bundle | yours | the font's, see [FONTS.md](FONTS.md#licensing) |
| Microsoft's WinUI runtime | those that ship it | Microsoft's own, see [WINUI.md](WINUI.md) |

GTK, libadwaita, WebKitGTK, AppKit, WebKit and the WebView2 runtime itself are
parts of the user's system. They are not in your program.

## The WebView2 loader

The crate `webview2-com-sys` has `WebView2LoaderStatic.lib` in its source: a
compiled library of Microsoft's (Microsoft.Web.WebView2 1.0.3800.47), which finds
the WebView2 runtime. It is linked into every Windows program with Aluminium's
Windows backend. The crate itself is under MIT, so `cargo deny`, `cargo about`
and the like report MIT, and not a word about the loader. Add the two files in
the table above by hand. The licence allows passing the loader on in a program
if its copyright notice, conditions and disclaimer go along. It does not allow
Microsoft's name to be used to promote the product.

## A Rust app

Nothing collects the notices for you yet. A tool such as
[`cargo about`](https://github.com/EmbarkStudios/cargo-about) lists the crates
of your program with their texts. Then add what is no crate: the icons, on
Windows the loader, and QuickJS-ng and React if you use `aluminium-js`.

For our own programs a script does all of it. In a checkout of this repository:

```sh
node packages/scripts/notices.mjs alu x86_64-pc-windows-msvc > THIRD_PARTY_NOTICES.txt
```

It stops at a crate without a licence text, at a crate that brings a compiled
library nobody has looked at, and when the loader is of another version than the
texts. Whoever passes on `alu` itself needs this file with it. What `alu build`
writes is your own code as JavaScript, and has nothing of ours in it.

## An app on Node or Bun

Each platform package on npm has `THIRD_PARTY_NOTICES.txt`, with all of the
above for its library. `@able.online/aluminium-react` has one for React. Keep
them when you bundle the packages into an app. Your other packages, and Node or
Bun if you ship them, have their own.
