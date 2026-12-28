//! Output written the way a PHP command writes it: Laravel's `info`, `warn` and `error` go to
//! stdout in their styles, and `table` draws Symfony's default ASCII table. The framework's own
//! methods write messages to stderr and draw a Unicode table, so a command whose output scripts or
//! operators read byte for byte writes through these instead.

use laravel::console::{Console, escape_markup};

use crate::support::strings::mb_strwidth;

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

/// `$this->components`: Laravel's console components, which keep one blank line between blocks.
/// A block's top margin is dropped when the output already ends in a blank line, as Laravel's
/// output style counts the new lines written.
pub struct Components<'a> {
    console: &'a mut Console,
    ends_blank: bool,
    /// The terminal width Symfony sees: the `COLUMNS` variable or 80, and at most 150.
    width: usize,
}

impl<'a> Components<'a> {
    pub fn new(console: &'a mut Console) -> Self {
        #[expect(
            clippy::disallowed_methods,
            reason = "the terminal's width, not a setting of the app"
        )]
        let width = std::env::var("COLUMNS")
            .ok()
            .and_then(|columns| columns.trim().parse::<usize>().ok())
            .unwrap_or(80)
            .min(150);

        Self {
            console,
            ends_blank: false,
            width,
        }
    }

    /// `$this->newLine()`.
    pub fn new_line(&mut self) {
        self.console.new_line();
        self.ends_blank = true;
    }

    /// `$this->components->info()`: a blue `INFO` badge before the message, with a blank line
    /// around it. Not [`info`]'s green line.
    pub fn info_badge(&mut self, message: &str) {
        if !self.ends_blank {
            self.console.new_line();
        }
        self.console
            .markup(format!("  <bg=blue;fg=white> INFO </> {}  ", escape_markup(message)));
        self.new_line();
    }

    /// `$this->components->error()`: a red `ERROR` badge, as [`Self::info_badge`].
    pub fn error_badge(&mut self, message: &str) {
        if !self.ends_blank {
            self.console.new_line();
        }
        self.console
            .markup(format!("  <bg=red;fg=white> ERROR </> {}  ", escape_markup(message)));
        self.new_line();
    }

    /// `$this->components->task()` once it's done, without the time PHP says it took.
    pub fn done(&mut self, description: &str) {
        let dots = self.width.saturating_sub(mb_strwidth(description) + 10);
        self.console.markup(format!(
            "  {} <fg=gray>{}</> <fg=green;options=bold>DONE</>",
            escape_markup(description),
            ".".repeat(dots)
        ));
        self.ends_blank = false;
    }

    /// `$this->components->twoColumnDetail()`: `first` and `second` at either end of a dotted
    /// line as wide as the terminal.
    pub fn two_column_detail(&mut self, first: &str, second: &str) {
        let dots = self.width.saturating_sub(mb_strwidth(first) + mb_strwidth(second) + 6);
        self.console.markup(format!(
            "  {} <fg=gray>{}</> {}  ",
            escape_markup(first),
            ".".repeat(dots),
            escape_markup(second)
        ));
        self.ends_blank = false;
    }
}

fn styled(console: &mut Console, style: &str, message: &str) {
    console.markup(format!("<{style}>{}</>", escape_markup(message)));
}

/// `$this->table($headers, $rows)`: Symfony's `default` style, every cell padded on the right to
/// its column's width, the header in green. With no rows, the header's border closes the table.
pub fn table<'a>(console: &mut Console, headers: impl AsRef<[&'a str]>, rows: &[impl AsRef<[String]>]) {
    for line in table_lines(headers.as_ref(), rows) {
        console.markup(line);
    }
}

/// The table's lines, as markup. A cell with line breaks takes as many lines.
fn table_lines(headers: &[&str], rows: &[impl AsRef<[String]>]) -> Vec<String> {
    let mut widths = vec![0; headers.len()];
    let cells = rows
        .iter()
        .flat_map(|row| row.as_ref().iter().map(String::as_str).enumerate());
    for (column, cell) in headers.iter().copied().enumerate().chain(cells) {
        for line in cell.split('\n') {
            widths[column] = widths[column].max(mb_strwidth(line));
        }
    }

    let border = widths
        .iter()
        .fold(String::from("+"), |line, width| line + &"-".repeat(width + 2) + "+");
    let row_lines = |cells: Vec<&str>, style: Option<&str>| -> Vec<String> {
        let cells: Vec<Vec<&str>> = cells.into_iter().map(|cell| cell.split('\n').collect()).collect();
        let height = cells.iter().map(Vec::len).max().unwrap_or_default();

        (0..height)
            .map(|index| {
                cells
                    .iter()
                    .zip(&widths)
                    .fold(String::from("|"), |line, (cell, width)| {
                        let text = cell.get(index).copied().unwrap_or_default();
                        let padded = format!("{}{}", escape_markup(text), " ".repeat(width - mb_strwidth(text)));
                        match style {
                            Some(style) => format!("{line} <{style}>{padded}</> |"),
                            None => format!("{line} {padded} |"),
                        }
                    })
            })
            .collect()
    };

    let mut lines = vec![border.clone()];
    lines.extend(row_lines(headers.to_vec(), Some("fg=green")));
    lines.push(border.clone());
    if !rows.is_empty() {
        lines.extend(
            rows.iter()
                .flat_map(|row| row_lines(row.as_ref().iter().map(String::as_str).collect(), None)),
        );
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
            table_lines(&["A", "Calls"], &[["日本é".to_owned(), "7".to_owned()]]),
            [
                "+-------+-------+",
                "| <fg=green>A    </> | <fg=green>Calls</> |",
                "+-------+-------+",
                "| 日本é | 7     |",
                "+-------+-------+",
            ]
        );
        assert_eq!(
            table_lines(&["Day"], &[] as &[[String; 1]]),
            ["+-----+", "| <fg=green>Day</> |", "+-----+"]
        );
    }
}
