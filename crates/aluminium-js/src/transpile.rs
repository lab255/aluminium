//! TypeScript type-stripping via oxc: parse, run the TypeScript transform,
//! and print plain JavaScript.
//!
//! The output is what QuickJS executes. oxc's code generator re-prints the
//! AST, so generated line numbers drift from the source; modules transpiled
//! for execution also get a source map (see [`crate::sourcemap`]) that maps
//! runtime stack frames back to the TypeScript. *Transpile-time* errors are
//! always reported against the original source with exact `file:line:col`.

use crate::sourcemap::LineMap;
use aluminium_core::AluError;
use oxc::allocator::Allocator;
use oxc::codegen::{Codegen, CodegenOptions};
use oxc::diagnostics::OxcDiagnostic;
use oxc::parser::Parser;
use oxc::semantic::SemanticBuilder;
use oxc::span::SourceType;
use oxc::transformer::{ReactRefreshOptions, TransformOptions, Transformer};
use std::path::Path;

/// Read `path` and transpile it to plain JavaScript. `.ts` sources are
/// type-stripped; already-plain JavaScript passes through the same pipeline
/// (parse + print), which validates it.
pub fn transpile_path(path: &Path) -> Result<String, AluError> {
    let source = std::fs::read_to_string(path)
        .map_err(|e| AluError::Script(format!("cannot read {}: {e}", path.display())))?;
    transpile_source(&source, path)
}

/// Transpile TypeScript (or JavaScript) source text to plain JavaScript.
///
/// `file` names the source in error messages and selects the dialect by
/// extension (unknown extensions are treated as TypeScript modules). Errors
/// are reported as [`AluError::Script`] with `file:line:col` locations.
pub fn transpile_source(source: &str, file: &Path) -> Result<String, AluError> {
    transpile(source, file, false, None).map(|(code, _)| code)
}

/// Transpile like [`transpile_source`], also returning the generated →
/// original position map used to rewrite runtime stack traces.
pub(crate) fn transpile_mapped(source: &str, file: &Path) -> Result<(String, LineMap), AluError> {
    transpile_for(source, file, None)
}

/// What a file gets that tells React of its components (Fast Refresh).
pub(crate) struct Refresh {
    /// Given the compiled code, what comes at its end: the definitions of
    /// `$RefreshReg$` and `$RefreshSig$`.
    pub tail: Box<dyn Fn(&str) -> String>,
}

/// [`transpile_mapped`], with the calls that tell React of the file's
/// components if there is a `refresh`.
pub(crate) fn transpile_for(
    source: &str,
    file: &Path,
    refresh: Option<&Refresh>,
) -> Result<(String, LineMap), AluError> {
    transpile(source, file, true, refresh).map(|(code, map)| (code, map.unwrap_or_default()))
}

fn transpile(
    source: &str,
    file: &Path,
    with_map: bool,
    refresh: Option<&Refresh>,
) -> Result<(String, Option<LineMap>), AluError> {
    let source_type = SourceType::from_path(file).unwrap_or_else(|_| SourceType::ts());
    let allocator = Allocator::default();

    let parsed = Parser::new(&allocator, source, source_type).parse();
    if parsed.panicked || parsed.diagnostics.has_errors() {
        return Err(AluError::Script(render_diagnostics(
            file,
            source,
            parsed.diagnostics.errors(),
        )));
    }
    let mut program = parsed.program;

    let semantic_ret = SemanticBuilder::new()
        .with_check_syntax_error(true)
        // Required by the TypeScript transform to lower `enum` correctly.
        .with_enum_eval(true)
        .build(&program);
    if semantic_ret.diagnostics.has_errors() {
        return Err(AluError::Script(render_diagnostics(
            file,
            source,
            semantic_ret.diagnostics.errors(),
        )));
    }
    let scoping = semantic_ret.semantic.into_scoping();

    // Default options run only the TypeScript and JSX transforms (plus
    // decorators if present); no ES down-leveling — QuickJS handles modern JS
    // natively.
    let mut options = TransformOptions::default();
    options.jsx.refresh = refresh.map(|_| ReactRefreshOptions::default());
    let transformed =
        Transformer::new(&allocator, file, &options).build_with_scoping(scoping, &mut program);
    if transformed.diagnostics.has_errors() {
        return Err(AluError::Script(render_diagnostics(
            file,
            source,
            transformed.diagnostics.errors(),
        )));
    }

    let options = CodegenOptions {
        source_map_path: with_map.then(|| file.to_path_buf()),
        ..CodegenOptions::default()
    };
    let generated = Codegen::new().with_options(options).build(&program);
    let map = generated.map.map(|map| {
        LineMap::from_tokens(map.get_tokens().map(|token| {
            (
                token.get_dst_line(),
                token.get_dst_col(),
                token.get_src_line(),
                token.get_src_col(),
            )
        }))
    });
    let mut code = generated.code;
    if let Some(refresh) = refresh {
        let tail = (refresh.tail)(&code);
        code.push_str(&tail);
    }
    Ok((code, map))
}

/// Is this an extension the loader should transpile before executing: with
/// types, or with JSX?
pub(crate) fn is_compiled(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("ts" | "mts" | "cts" | "tsx" | "jsx")
    )
}

/// Format diagnostics as `file:line:col: message`, one per line.
fn render_diagnostics<'d>(
    file: &Path,
    source: &str,
    errors: impl Iterator<Item = &'d OxcDiagnostic>,
) -> String {
    let mut lines = Vec::new();
    for diagnostic in errors {
        // Of a name that is declared twice, the second place is the wrong one.
        let labels = diagnostic.labels.as_slice();
        let twice = diagnostic.message.contains("already been declared");
        let location = if twice { labels.last() } else { labels.first() }
            .map(|label| line_col(source, label.offset() as usize));
        let head = match location {
            Some((line, col)) => format!("{}:{line}:{col}", file.display()),
            None => file.display().to_string(),
        };
        let mut msg = format!("{head}: {}", diagnostic.message);
        if let Some(help) = &diagnostic.help {
            msg.push_str(&format!(" (help: {help})"));
        }
        lines.push(msg);
    }
    if lines.is_empty() {
        lines.push(format!("{}: failed to parse", file.display()));
    }
    lines.join("\n")
}

/// 1-based (line, column) of a byte offset in `source`. Columns count
/// characters, not bytes — editors jump to character columns, so multibyte
/// text earlier on the line must not shift the reported location.
fn line_col(source: &str, offset: usize) -> (usize, usize) {
    let mut clamped = offset.min(source.len());
    while !source.is_char_boundary(clamped) {
        clamped -= 1;
    }
    let prefix = &source[..clamped];
    let line = prefix.matches('\n').count() + 1;
    let line_start = prefix.rfind('\n').map_or(0, |newline| newline + 1);
    let col = source[line_start..clamped].chars().count() + 1;
    (line, col)
}
