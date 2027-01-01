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
const PACKAGE_FILES: [Module; 6] =
    ours!["index.js" "host.js" "renderer.js" "rows.js" "ui.js" "version.js"];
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
    if let Some(file) = name.strip_prefix("react/") {
        return Some(Err(format!("'react' has no '{file}' here")));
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
    #[cfg(test)]
    tests::LOADED.with_borrow_mut(|all| all.push(name.to_string()));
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
    let jsx = path.ends_with(".tsx") || path.ends_with(".jsx");
    if !jsx && !names_react(source) && !calls_a_hook(source) {
        return None;
    }
    let id = serde_json::Value::from(format!("{path} "));
    let tail = move |code: &str| {
        // JSX names React once it is compiled. What does not is perhaps none
        // of it, and does not load it.
        let from = if names_react(code) { "now" } else { "late" };
        // At the end, so that every line stays where the map has it.
        format!(
            "\nimport {{ register as $AluRegister$, sign as $AluSign$ }} from \"{PLACE}{from}.js\";\
             \nfunction $RefreshSig$() {{ return $AluSign$({mark}); }}\
             \nfunction $RefreshReg$(type, id) {{ $AluRegister$(type, {id} + id, {mark}); }}\n"
        )
    };
    Some(Refresh {
        tail: Box::new(tail),
    })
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

#[cfg(test)]
mod tests {
    use crate::{load_app, ScriptApp, ScriptUi};
    use std::cell::RefCell;
    use std::path::PathBuf;

    thread_local! {
        /// The modules of React that were read, on this thread.
        pub(super) static LOADED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    /// A directory of a test's own, removed at its end.
    struct Project(PathBuf);

    impl Project {
        fn new(name: &str, files: &[(&str, &str)]) -> Project {
            let root =
                std::env::temp_dir().join(format!("alu react {} {name}", std::process::id()));
            for (path, text) in files {
                let file = root.join(path);
                std::fs::create_dir_all(file.parent().expect("a parent")).expect("a directory");
                std::fs::write(file, text).expect("a file");
            }
            Project(root)
        }
        fn load(&self) -> Result<ScriptApp, String> {
            LOADED.take();
            load_app(&self.0.join("app.tsx")).map_err(|e| e.to_string())
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn texts(ui: &ScriptUi) -> Vec<String> {
        let dump = aluminium_capi::driver::dump(ui);
        let widgets = dump["widgets"].as_array().expect("widgets").iter();
        widgets
            .filter_map(|w| w["text"].as_str())
            .filter(|t| !t.is_empty())
            .map(String::from)
            .collect()
    }

    const COUNTER: &str = "import { useState, version } from 'react';
import { Button, run, Text, VStack } from '@able.online/aluminium-react';
function Counter() {
  const [n, setN] = useState(0);
  return <VStack><Text>{`${version.split('.')[0]}: ${n}`}</Text><Button label=\"add\" onInvoke={() => setN(n + 1)} /></VStack>;
}
run({ title: 'Counter' }, <Counter />);
";

    #[test]
    fn an_app_of_react_runs_with_the_production_build() {
        let app = Project::new("runs", &[("app.tsx", COUNTER)]);
        let script = app.load().expect("it loads");
        let mut ui = script.app.headless();
        assert_eq!(texts(&ui), ["19: 0", "add"]);
        ui.click("add");
        assert_eq!(texts(&ui), ["19: 1", "add"]);
        assert_eq!(script.errors.messages(), [""; 0]);
        let loaded = LOADED.take();
        assert!(loaded.contains(&"vendor.js".into()), "{loaded:?}");
        assert!(!loaded.contains(&"ours/refresh.js".into()), "{loaded:?}");
    }

    /// The development build renders twice in StrictMode, the other once.
    #[test]
    fn alu_run_has_the_production_build() {
        let strict = "import { StrictMode } from 'react';
import { run, Text } from '@able.online/aluminium-react';
globalThis.renders = 0;
const App = () => <Text>{(renders++, 'strict')}</Text>;
run({ title: 'Strict' }, <StrictMode><App /></StrictMode>);
";
        let app = Project::new("strict", &[("app.tsx", strict)]);
        let renders = |script: ScriptApp| {
            let _ui = script.app.headless();
            script.runtime.eval("renders")
        };
        assert_eq!(renders(app.load().expect("it loads")).as_deref(), Ok("1"));
        #[cfg(feature = "dev")]
        {
            let script = crate::load_app_with_development_react(&app.0.join("app.tsx"));
            assert_eq!(renders(script.expect("it loads")).as_deref(), Ok("2"));
        }
    }

    #[test]
    fn an_app_without_react_reads_nothing_of_it() {
        let signals = "import { run, Text } from '@able.online/aluminium';
const useThing = () => 'signals';
run({ title: 'S' }, () => Text(useThing()));
";
        let app = Project::new("without", &[("app.tsx", signals)]);
        let ui = app.load().expect("it loads").app.headless();
        assert_eq!(texts(&ui), ["signals"]);
        assert_eq!(LOADED.take(), [""; 0]);

        #[cfg(feature = "dev")]
        {
            let session = aluminium_capi::dev::DevSession::new(Default::default());
            let script = crate::load_app_dev(&app.0.join("app.tsx"), &session).expect("dev mode");
            assert_eq!(texts(&script.app.headless()), ["signals"]);
            // `useThing` looks like a hook. That costs it one small module, and no React.
            assert_eq!(LOADED.take(), ["late.js"]);
        }
    }

    #[test]
    fn the_react_of_a_node_modules_is_not_a_second_one() {
        let other = "throw new Error('the other React');";
        let package = "{ \"type\": \"module\", \"main\": \"index.js\" }";
        let app = Project::new(
            "one",
            &[
                ("app.tsx", COUNTER),
                ("node_modules/react/index.js", other),
                ("node_modules/react/package.json", package),
                ("node_modules/react/jsx-runtime.js", other),
                ("node_modules/@able.online/aluminium-react/index.js", other),
                (
                    "node_modules/@able.online/aluminium-react/package.json",
                    package,
                ),
            ],
        );
        let ui = app.load().expect("it loads").app.headless();
        assert_eq!(texts(&ui), ["19: 0", "add"]);
        assert_eq!(
            LOADED.take().iter().filter(|m| *m == "vendor.js").count(),
            1
        );
    }

    /// [`super::PACKAGE_FILES`] and [`super::PACKAGE_DEV`] name the files one by
    /// one: a new one of the package would be missing in `alu` only.
    #[cfg(feature = "dev")]
    #[test]
    fn every_script_and_export_of_the_package_is_here() {
        let manifest = include_str!("../../../packages/aluminium-react/package.json");
        let manifest: serde_json::Value = serde_json::from_str(manifest).expect("JSON");
        let files = manifest["files"].as_array().expect("files").iter();
        let mut scripts: Vec<&str> = files
            .filter_map(|f| f.as_str())
            .filter(|f| f.ends_with(".js"))
            .collect();
        let ours = super::PACKAGE_FILES.iter().chain(&super::PACKAGE_DEV);
        let mut here: Vec<&str> = ours.map(|(name, _)| *name).collect();
        scripts.sort_unstable();
        here.sort_unstable();
        assert_eq!(here, scripts);

        for name in manifest["exports"].as_object().expect("exports").keys() {
            if name == "./package.json" {
                continue;
            }
            let name = format!("{}{}", super::OURS, name.trim_start_matches('.'));
            let found = super::resolve("app.tsx", &name).expect("a name of ours");
            let place = found.unwrap_or_else(|why| panic!("{name}: {why}"));
            assert!(super::source(&place, true).is_some(), "{name}: {place}");
        }
    }

    #[test]
    fn what_is_not_there_is_named() {
        for (name, says) in [
            ("react/compiler-runtime", "'react' has no 'compiler-runtime' here"),
            (
                "@able.online/aluminium-react/renderer.js",
                "'@able.online/aluminium-react' has no '/renderer.js'",
            ),
            (
                "jotai",
                "only '@able.online/aluminium', 'react' and '@able.online/aluminium-react' and relative",
            ),
            ("react-reconciler", "only '@able.online/aluminium', 'react'"),
        ] {
            let app = Project::new("missing", &[("app.tsx", &format!("import '{name}';\n"))]);
            let said = app.load().err().expect("it does not load");
            assert!(said.contains(says), "{name}: {said}");
        }
    }

    #[cfg(feature = "dev")]
    #[test]
    fn a_file_of_react_is_known_by_its_imports_its_name_or_its_hooks() {
        let marked = |path: &str, source: &str| {
            let refresh = super::refresh(path, 3, source)?;
            let file = std::path::Path::new(path);
            let code = crate::transpile::transpile_for(source, file, Some(&refresh));
            Some(code.expect("it compiles").0.contains("/now.js"))
        };
        // Some(true): with React. Some(false): only once that is there.
        for with in [
            ("a.js", "import { useState } from 'react';"),
            ("a.js", "import \"react/jsx-runtime\";"),
            (
                "a.js",
                "import * as all from '@able.online/aluminium-react';",
            ),
            ("a.tsx", "export const a = <b />;"),
        ] {
            assert_eq!(marked(with.0, with.1), Some(true), "{with:?}");
        }
        assert_eq!(marked("a.tsx", "export const a = 1;"), Some(false));
        assert_eq!(marked("a.ts", "const n = useCount<number>(1)"), Some(false));
        for plain in [
            "from 'react-query'",
            "reuseState(1)",
            "used(1)",
            "const useX = 1",
            "'reactive'",
        ] {
            assert_eq!(marked("a.js", plain), None, "{plain}");
        }
    }
}
