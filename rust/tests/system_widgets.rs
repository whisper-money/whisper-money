//! `App\Enums\SystemWidget` against the TypeScript widget registry the dashboard draws from,
//! ported from `tests/Unit/SystemWidgetRegistryParityTest.php`: a widget added, renamed or
//! resized on one side fails here until the other side follows.

use std::collections::HashMap;

use app::enums::{SystemWidget, WidgetHeight, WidgetWidth};

fn widgets_source(file: &str) -> String {
    let path = format!(
        "{}/../resources/js/components/dashboard/widgets/{file}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// The single-quoted strings of `text`, in order.
fn quoted(text: &str) -> Vec<String> {
    text.split('\'').skip(1).step_by(2).map(str::to_owned).collect()
}

/// The text between `start` and the next `end` after it.
fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let rest = &text[text.find(start).unwrap_or_else(|| panic!("no `{start}`")) + start.len()..];
    &rest[..rest.find(end).unwrap_or(rest.len())]
}

#[derive(Debug, PartialEq)]
struct Sizes {
    default: (String, String),
    widths: Vec<String>,
    heights: Vec<String>,
}

/// Each registry entry's id and sizes, with the shared size lists (`HALF_OR_FULL`,
/// `WIDGET_WIDTHS`…) resolved to their values.
fn typescript_system_widgets() -> HashMap<String, Sizes> {
    let source = widgets_source("registry.ts") + &widgets_source("types.ts");
    let lists: HashMap<&str, Vec<String>> = source
        .lines()
        .filter_map(|line| {
            let declaration = line.trim().strip_prefix("export ").unwrap_or(line.trim());
            let declaration = declaration.strip_prefix("const ")?;
            let name = declaration.split([':', ' ']).next()?;
            let list = declaration.split_once("= [")?.1;
            Some((name, quoted(list)))
        })
        .collect();
    let resolve = |expression: &str| {
        let expression = expression.trim().trim_end_matches(',');
        lists.get(expression).cloned().unwrap_or_else(|| quoted(expression))
    };

    source
        .split("id: '")
        .skip(1)
        .filter(|entry| entry.contains("defaultSize:"))
        .map(|entry| {
            let id = entry[..entry.find('\'').unwrap()].to_owned();
            let default = quoted(between(entry, "defaultSize: {", "}"));
            let sizes = Sizes {
                default: (default[0].clone(), default[1].clone()),
                widths: resolve(between(entry, "allowedWidths: ", "\n")),
                heights: resolve(between(entry, "allowedHeights: ", "\n")),
            };
            (id, sizes)
        })
        .collect()
}

#[test]
fn system_widgets_are_the_typescript_registrys_in_the_same_order() {
    let ids = quoted(between(&widgets_source("registry.ts"), "SYSTEM_WIDGET_IDS = [", "]"));
    let rust: Vec<&str> = SystemWidget::ALL.iter().map(|widget| widget.as_str()).collect();
    assert_eq!(rust, ids);

    let mut registered: Vec<String> = typescript_system_widgets().into_keys().collect();
    let mut expected = ids.clone();
    registered.sort();
    expected.sort();
    assert_eq!(registered, expected);
}

#[test]
fn system_widgets_have_the_sizes_of_the_typescript_registry() {
    let widgets = typescript_system_widgets();
    let names = |values: &[&str]| values.iter().map(|value| (*value).to_owned()).collect::<Vec<_>>();

    for widget in SystemWidget::ALL {
        let (width, height) = widget.default_size();
        let expected = Sizes {
            default: (width.as_str().to_owned(), height.as_str().to_owned()),
            widths: names(
                &widget
                    .allowed_widths()
                    .iter()
                    .map(|width| width.as_str())
                    .collect::<Vec<_>>(),
            ),
            heights: names(
                &widget
                    .allowed_heights()
                    .iter()
                    .map(|height| height.as_str())
                    .collect::<Vec<_>>(),
            ),
        };
        assert_eq!(widgets[widget.as_str()], expected, "{}", widget.as_str());
    }
}

#[test]
fn widget_sizes_are_the_typescript_types() {
    let types = widgets_source("types.ts");

    let widths: Vec<&str> = WidgetWidth::ALL.iter().map(|width| width.as_str()).collect();
    let heights: Vec<&str> = WidgetHeight::ALL.iter().map(|height| height.as_str()).collect();
    assert_eq!(widths, quoted(between(&types, "type WidgetWidth = ", ";")));
    assert_eq!(heights, quoted(between(&types, "type WidgetHeight = ", ";")));
}
