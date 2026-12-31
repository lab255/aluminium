//! React, built in: an app imports `react` and `@able.online/aluminium-react` as
//! it does with npm, and finds them here.
//!
//! There is one React, this one, whatever is in a `node_modules` beside the
//! app: `alu` reads no packages. An app that imports none of it pays nothing
//! at its start, as a module is read and compiled when it is imported.
//!
//! What is under `react/` is made by `packages/scripts/react-bundle.mjs`, but
//! for `late.js` and `now.js`. Dev mode has React's development build, which
//! Fast Refresh needs.

use crate::engine::PACKAGE;
#[cfg(feature = "dev")]
use crate::transpile::Refresh;

/// What the names of these modules begin with. It looks like a path, for
/// dev.js, which knows by the stack whether React itself makes a call.
pub(crate) const PLACE: &str = "/alu:react/";

/// The package of this repository, by the name an app imports.
const OURS: &str = "@able.online/aluminium-react";

/// What `react` is for an app's own modules in dev mode.
#[cfg(feature = "dev")]
pub(crate) const DEV_REACT: &str = "@able.online/aluminium-react/react-dev.js";

type Module = (&'static str, &'static str);

macro_rules! ours {
    ($($file:literal)*) => {
        [$(($file, include_str!(concat!("../../../packages/aluminium-react/", $file)))),*]
    };
}
macro_rules! theirs {
    ($mode:literal: $($file:literal)*) => {
        [$(($file, include_str!(concat!("react/", $mode, "/", $file)))),*]
    };
}

/// The package's files, with [`OURS`] before their names.
const PACKAGE_FILES: [Module; 5] = ours!["index.js" "host.js" "renderer.js" "rows.js" "ui.js"];
const PRODUCTION: [Module; 4] =
    theirs!["production": "vendor.js" "react.js" "jsx-runtime.js" "jsx-dev-runtime.js"];

#[cfg(feature = "dev")]
const PACKAGE_DEV: [Module; 2] = ours!["refresh.js" "react-dev.js"];
#[cfg(feature = "dev")]
const DEVELOPMENT: [Module; 6] = {
    let [a, b, c, d] =
        theirs!["development": "vendor.js" "react.js" "jsx-runtime.js" "jsx-dev-runtime.js"];
    [
        a,
        b,
        c,
        d,
        ("late.js", include_str!("react/late.js")),
        ("now.js", include_str!("react/now.js")),
    ]
};

/// What only the package itself imports: a part of `vendor.js` each.
const INNER: [Module; 3] = [
    (
        "react-reconciler",
        "export { reconciler as default } from './vendor.js';",
    ),
    (
        "react-reconciler/constants.js",
        "import { constants } from './vendor.js';\
         export const { ConcurrentRoot, DefaultEventPriority, DiscreteEventPriority, NoEventPriority } = constants;",
    ),
    (
        "react-refresh/runtime",
        "export { refresh as default } from './vendor.js';",
    ),
];

fn find(modules: &[Module], name: &str) -> Option<&'static str> {
    modules.iter().find(|(n, _)| *n == name).map(|(_, s)| *s)
}

/// The name of the module that `name` is in the module `base`, if it is one of
/// these. `Some(Err(..))` says why it is none, though it looks like one.
pub(crate) fn resolve(base: &str, name: &str) -> Option<Result<String, String>> {
    let inside = base.strip_prefix(PLACE);
    let found = |path: &str| Some(Ok(format!("{PLACE}{path}")));
    match name {
        "react" | "react/jsx-runtime" | "react/jsx-dev-runtime" => {
            let file = name.strip_prefix("react/").unwrap_or("react");
            return found(&format!("{file}.js"));
        }
        "react-reconciler" | "react-reconciler/constants.js" | "react-refresh/runtime"
            if inside.is_some() =>
        {
            return found(name);
        }
        _ => {}
    }
    if let Some(rest) = name.strip_prefix(OURS) {
        return match rest {
            "" => found("ours/index.js"),
            "/refresh.js" | "/react-dev.js" => found(&format!("ours{rest}")),
            _ if rest.starts_with('/') => Some(Err(format!("'{OURS}' has no '{rest}'"))),
            _ => None,
        };
    }
    if name.starts_with("react/") {
        return Some(Err(format!("'react' has no '{}' here", &name[6..])));
    }
    if let (Some(inside), Some(file)) = (inside, name.strip_prefix("./")) {
        let ours = inside.starts_with("ours/");
        return found(&format!("{}{file}", if ours { "ours/" } else { "" }));
    }
    name.starts_with(PLACE).then(|| Ok(name.into()))
}

/// The source of the module `name`, as [`resolve`] gives it.
pub(crate) fn source(name: &str, dev: bool) -> Option<&'static str> {
    let name = name.strip_prefix(PLACE)?;
    let _ = dev;
    if let Some(file) = name.strip_prefix("ours/") {
        #[cfg(feature = "dev")]
        if let (true, Some(source)) = (dev, find(&PACKAGE_DEV, file)) {
            return Some(source);
        }
        return find(&PACKAGE_FILES, file);
    }
    if let Some(source) = find(&INNER, name) {
        return Some(source);
    }
    #[cfg(feature = "dev")]
    if dev {
        return find(&DEVELOPMENT, name);
    }
    find(&PRODUCTION, name)
}

/// How the file `path` of an app with the text `source` is compiled in dev
/// mode, so that React knows its components again after a reload; `None` for
/// one that has none. By the same rules as `host/jsx.js` of the package.
#[cfg(feature = "dev")]
pub(crate) fn refresh(path: &str, mark: u64, source: &str) -> Option<Refresh> {
    let names = names_react(source);
    let jsx = path.ends_with(".tsx") || path.ends_with(".jsx");
    if !names && !jsx && !calls_a_hook(source) {
        return None;
    }
    let from = if names || jsx { "now" } else { "late" };
    let id = serde_json::Value::from(format!("{path} "));
    // At the end, so that every line stays where the map has it.
    let tail = format!(
        "\nimport {{ register as $AluRegister$, sign as $AluSign$ }} from \"{PLACE}{from}.js\";\
         \nfunction $RefreshSig$() {{ return $AluSign$({mark}); }}\
         \nfunction $RefreshReg$(type, id) {{ $AluRegister$(type, {id} + id, {mark}); }}\n"
    );
    Some(Refresh { tail })
}

/// Whether a module name in quotes is React's or ours.
#[cfg(feature = "dev")]
pub(crate) fn names_react(source: &str) -> bool {
    ["react", OURS].iter().any(|package| {
        source.match_indices(package).any(|(at, _)| {
            let quote = source[..at].chars().next_back();
            let end = source[at + package.len()..].chars().next();
            matches!(quote, Some('\'' | '"')) && (end == quote || end == Some('/'))
        })
    })
}

/// Whether something named as a hook is called: `use`, a capital, and what
/// follows a name.
#[cfg(feature = "dev")]
fn calls_a_hook(source: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    source.match_indices("use").any(|(at, _)| {
        let rest = &source[at + 3..];
        !source[..at].chars().next_back().is_some_and(word)
            && rest.starts_with(|c: char| c.is_ascii_uppercase())
            && rest
                .trim_start_matches(word)
                .trim_start()
                .starts_with(['(', '<'])
    })
}

/// For an import that is found nowhere: what there is.
pub(crate) fn known() -> String {
    format!("'{PACKAGE}', 'react' and '{OURS}'")
}
