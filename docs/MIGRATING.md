# Migrating

Source changes needed when upgrading Aluminium across a breaking change.

## Non-exhaustive types and `ColorValue`

Several public types are now `#[non_exhaustive]`, so new fields and variants
can be added in minor releases. The full list is in
[the backend contract](BACKEND_CONTRACT.md#protocol-evolution-and-capabilities).
For applications this changes three things.

### Struct literals for `Style`, `Window` and `FileDialogOptions`

A non-exhaustive struct cannot be built with a literal outside the crate,
including the `..Default::default()` form. That is error E0639: "cannot
create non-exhaustive struct using struct expression".

Use the constructors and builder methods instead, or start from the default
and assign fields:

```rust
// Before
let style = Style { height: Dim::Percent(50.0), ..Style::default() };
let window = Window { width: 800.0, height: 600.0, ..Window::new("App", content) };
let options = FileDialogOptions {
    title: "Export".into(),
    allowed_extensions: vec!["csv".into()],
    ..Default::default()
};

// After
let mut style = Style::default();
style.height = Dim::Percent(50.0);
let window = Window::new("App", content).size(800.0, 600.0);
let options = FileDialogOptions::new("Export").allowed_extensions(["csv"]);
```

Reading and assigning public fields still works: `style.height = …`,
`window.title`, and so on.

### Colours are `ColorValue`

`WindowBackground::Solid` and the colour props (`TextColor`, `Background`,
`BorderColor`, `ImageTint`) now hold a `ColorValue`. A `ColorValue` is either
a concrete `Rgba` or a named platform `SystemColor` that follows light and
dark mode. Passing an `Rgba` directly is a type mismatch, error E0308.
Convert it with `.into()`, or use a system colour:

```rust
// Before
Window::new("App", content).background(WindowBackground::Solid(rgba))

// After
Window::new("App", content).background(WindowBackground::Solid(rgba.into()))
Window::new("App", content)
    .background(WindowBackground::Solid(SystemColor::WindowBackground.into()))
```

View builders that take a colour, such as `Text::color` and
`Surface::background`, still accept `Rgba`.

### Matching on protocol enums

Code outside the crate that matches on a non-exhaustive enum, such as
`Appearance`, `WindowAppearance` or `ImageFit`, needs a wildcard arm:
`_ => …`.
