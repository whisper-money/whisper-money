//! Output written the way a PHP command writes it: Laravel's `info`, `warn` and `error` go to
//! stdout in their styles, and `table` draws Symfony's default ASCII table. The framework's own
//! methods write messages to stderr and draw a Unicode table, so a command whose output scripts or
//! operators read byte for byte writes through these instead.

use laravel::console::{Console, escape_markup};

use crate::support::php_str::mb_strwidth;

/// `$this->info()`: green.
pub fn info(console: &mut Console, message: &str) {
    styled(console, "fg=green", message);
}

/// `$this->warn()`: yellow.
pub fn warn(console: &mut Console, message: &str) {
    styled(console, "fg=yellow", message);
}

/// `$this->error()`: white on red. Stdout, as in PHP, not stderr.
pub fn error(console: &mut Console, message: &str) {
    styled(console, "fg=white;bg=red", message);
}

/// `$this->line("<options=bold>…</>")`.
pub fn bold(console: &mut Console, message: &str) {
    styled(console, "options=bold", message);
}

fn styled(console: &mut Console, style: &str, message: &str) {
    console.markup(format!("<{style}>{}</>", escape_markup(message)));
}

/// `$this->table($headers, $rows)`: Symfony's `default` style, every cell padded on the right to
/// its column's width, the header in green. With no rows, the header's border closes the table.
pub fn table<const N: usize>(console: &mut Console, headers: [&str; N], rows: &[[String; N]]) {
    for line in table_lines(headers, rows) {
        console.markup(line);
    }
}

/// The table's lines, as markup.
fn table_lines<const N: usize>(headers: [&str; N], rows: &[[String; N]]) -> Vec<String> {
    let mut widths = headers.map(mb_strwidth);
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(mb_strwidth(cell));
        }
    }

    let border = widths
        .iter()
        .fold(String::from("+"), |line, width| line + &"-".repeat(width + 2) + "+");
    let line = |cells: &[&str], style: Option<&str>| {
        cells
            .iter()
            .zip(&widths)
            .fold(String::from("|"), |line, (cell, width)| {
                let padded = format!("{}{}", escape_markup(cell), " ".repeat(width - mb_strwidth(cell)));
                match style {
                    Some(style) => format!("{line} <{style}>{padded}</> |"),
                    None => format!("{line} {padded} |"),
                }
            })
    };

    let mut lines = vec![border.clone(), line(&headers, Some("fg=green")), border.clone()];
    if !rows.is_empty() {
        lines.extend(rows.iter().map(|row| line(&row.each_ref().map(String::as_str), None)));
        lines.push(border);
    }

    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_pads_each_column_to_its_widest_cell() {
        assert_eq!(
            table_lines(["A", "Calls"], &[["日本é".to_owned(), "7".to_owned()]]),
            [
                "+-------+-------+",
                "| <fg=green>A    </> | <fg=green>Calls</> |",
                "+-------+-------+",
                "| 日本é | 7     |",
                "+-------+-------+",
            ]
        );
        assert_eq!(
            table_lines(["Day"], &[]),
            ["+-----+", "| <fg=green>Day</> |", "+-----+"]
        );
    }
}
