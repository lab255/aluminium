//! Golden tests for the oxc type-stripping pipeline.

use aluminium_js::transpile_source;
use std::path::Path;

#[test]
fn strips_interfaces_generics_and_annotations() {
    let ts = r#"
interface Todo {
  id: number;
  title: string;
  done: boolean;
}
type Maybe<T> = T | undefined;

function ident<T>(x: T): T {
  return x;
}

enum Direction {
  Up,
  Down,
}

const t: Todo = { id: 1, title: 'hi' as string, done: false };
const d: Direction = Direction.Up;
let m: Maybe<number> = ident<number>(t.id);
export const out: string = `${t.title}:${m}:${d}`;
"#;
    let js = transpile_source(ts, Path::new("golden.ts")).expect("transpile");

    // Type-only constructs are gone.
    assert!(!js.contains("interface"), "output:\n{js}");
    assert!(!js.contains("Maybe"), "output:\n{js}");
    assert!(!js.contains(": number"), "output:\n{js}");
    assert!(!js.contains(" as "), "output:\n{js}");
    // Value-level code survives; enums are lowered to runtime objects.
    assert!(js.contains("function ident(x)"), "output:\n{js}");
    assert!(js.contains("Direction"), "output:\n{js}");
    assert!(js.contains("export const out"), "output:\n{js}");

    // The output must itself be valid JavaScript: round-trip it through the
    // same pipeline as a .js module.
    transpile_source(&js, Path::new("golden.js")).expect("stripped output must be runnable JS");
}

#[test]
fn syntax_errors_report_file_line_and_column() {
    let ts = "let a = 1;\nlet b = 2;\nconst x: = 5;\n";
    let err = transpile_source(ts, Path::new("bad.ts")).expect_err("must fail");
    let message = err.to_string();
    assert!(
        message.contains("bad.ts:3:"),
        "expected a bad.ts:3:<col> location, got: {message}"
    );
}

#[test]
fn error_columns_count_characters_not_bytes() {
    // Two 'é' (2 UTF-8 bytes each) precede the error, so the byte offset of
    // the bad token is 23 but its character column is 22.
    let ts = "let éé = 1; const y: = 2;\n";
    let err = transpile_source(ts, Path::new("multibyte.ts")).expect_err("must fail");
    let message = err.to_string();
    assert!(
        message.contains("multibyte.ts:1:22"),
        "expected the character column (22), got: {message}"
    );
}

#[test]
fn plain_javascript_passes_through() {
    let js_in = "export function add(a, b) {\n  return a + b;\n}\n";
    let js_out = transpile_source(js_in, Path::new("plain.js")).expect("js passes");
    assert!(js_out.contains("export function add(a, b)"));
}

#[test]
fn a_name_declared_twice_is_wrong_at_its_second_place() {
    let source = "const a = 1;\nconst b = 2;\nconst a = 3;\n";
    let error = transpile_source(source, Path::new("app.ts")).unwrap_err();
    assert!(error.to_string().contains("app.ts:3:7: "), "{error}");
}
