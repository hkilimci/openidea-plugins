//! Reads `dotnet ef --prefix-output`: every line starts with its level
//! (`info:    `, `warn:    `, `error:   `, `data:    `, `verbose: `). Messages
//! go to the Output tab without the prefix, data lines (`--json`) are kept for
//! the plugin, errors are kept for the notification. Lines without a prefix
//! (MSBuild, the .NET host) are shown as they are.

/// One stream of one run. Output arrives in chunks that need not end at a line break.
#[derive(Debug, Default)]
pub struct EfOutput {
    pending: String,
    data: String,
    errors: Vec<String>,
    last_line: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
    Info,
    Verbose,
    Data,
    Plain,
}

/// `--prefix-output` pads its prefixes to this many columns.
const PREFIX_WIDTH: usize = 9;

/// The level of a line and its text without the prefix.
pub fn classify(line: &str) -> (Level, &str) {
    const PREFIXES: [(&str, Level); 5] = [
        ("error:", Level::Error),
        ("warn:", Level::Warning),
        ("info:", Level::Info),
        ("verbose:", Level::Verbose),
        ("data:", Level::Data),
    ];
    for (prefix, level) in PREFIXES {
        if let Some(rest) = line.strip_prefix(prefix) {
            // The prefixes are padded to 9 columns; spaces past that are the
            // text's own (the indentation of a SQL script, say).
            let pad = rest
                .bytes()
                .take(PREFIX_WIDTH.saturating_sub(prefix.len()).max(1))
                .take_while(|b| *b == b' ')
                .count();
            return (level, &rest[pad..]);
        }
    }
    (Level::Plain, line)
}

impl EfOutput {
    /// Takes a chunk; returns the text to show for the lines it completed.
    pub fn feed(&mut self, chunk: &str) -> String {
        self.pending.push_str(chunk);
        let mut shown = String::new();
        while let Some(end) = self.pending.find('\n') {
            let line: String = self.pending.drain(..=end).collect();
            self.line(line.trim_end_matches(['\n', '\r']), &mut shown);
        }
        shown
    }

    /// The text of a last line without a line break.
    pub fn finish(&mut self) -> String {
        let mut shown = String::new();
        if !self.pending.is_empty() {
            let line = std::mem::take(&mut self.pending);
            self.line(line.trim_end_matches('\r'), &mut shown);
        }
        shown
    }

    fn line(&mut self, line: &str, shown: &mut String) {
        let (level, text) = classify(line);
        match level {
            Level::Data => {
                self.data.push_str(text);
                self.data.push('\n');
                return;
            }
            Level::Error => {
                shown.push_str("error: ");
                if !text.trim().is_empty() {
                    self.errors.push(text.trim().to_owned());
                }
            }
            Level::Warning => shown.push_str("warning: "),
            _ => {}
        }
        shown.push_str(text);
        shown.push('\n');
        if !text.trim().is_empty() {
            self.last_line = text.trim().to_owned();
        }
    }

    /// What the data lines said (the `--json` result), joined.
    pub fn data(&self) -> &str {
        &self.data
    }

    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    /// The last line with text, for the progress indicator.
    pub fn last_line(&self) -> &str {
        &self.last_line
    }
}

/// The file `migrations add --json` reports as `migrationFile`.
pub fn migration_file(data: &str) -> Option<String> {
    json_string(data, "migrationFile")
}

/// The file `dbcontext scaffold --json` reports as `contextFile`.
pub fn context_file(data: &str) -> Option<String> {
    json_string(data, "contextFile")
}

/// A string property of the `--json` object among the data lines.
fn json_string(data: &str, key: &str) -> Option<String> {
    let start = data.find('{')?;
    let end = data.rfind('}')?;
    let value: serde_json::Value = serde_json::from_str(data.get(start..=end)?).ok()?;
    value.get(key)?.as_str().map(str::to_owned)
}

/// Whether the output says the `dotnet-ef` tool is not installed.
pub fn tool_missing(text: &str) -> bool {
    text.contains("dotnet-ef does not exist")
        || text.contains("No executable found matching command \"dotnet-ef\"")
        || (text.contains("Could not execute because the specified command or file was not found")
            && text.contains("dotnet-ef"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_prefixes_and_keeps_data_and_errors_apart() {
        let mut out = EfOutput::default();
        let mut shown = out.feed("info:    Build started...\r\ninfo:    Build succ");
        shown += &out.feed(
            "eeded.\nwarn:    An operation was scaffolded that may result in the loss of data.\n",
        );
        shown += &out.feed("data:    {\ndata:      \"migrationFile\": \"C:\\\\src\\\\Migrations\\\\20240101_X.cs\"\ndata:    }\n");
        shown += &out.feed("error:   Something went wrong.\nPlain MSBuild line");
        shown += &out.finish();
        assert_eq!(
            shown,
            "Build started...\nBuild succeeded.\n\
             warning: An operation was scaffolded that may result in the loss of data.\n\
             error: Something went wrong.\nPlain MSBuild line\n"
        );
        assert_eq!(out.errors(), ["Something went wrong."]);
        assert_eq!(out.last_line(), "Plain MSBuild line");
        assert_eq!(
            migration_file(out.data()).as_deref(),
            Some(r"C:\src\Migrations\20240101_X.cs")
        );
    }

    #[test]
    fn classifies_padded_prefixes() {
        assert_eq!(
            classify("verbose: Using project 'x'."),
            (Level::Verbose, "Using project 'x'.")
        );
        assert_eq!(classify("info:    Done."), (Level::Info, "Done."));
        assert_eq!(classify("information: x"), (Level::Plain, "information: x"));
        assert_eq!(
            classify("data:        CREATE TABLE x ("),
            (Level::Data, "    CREATE TABLE x ("),
            "a script keeps its indentation"
        );
    }

    #[test]
    fn real_migrations_add_json() {
        let data = "{\n  \"migrationFile\": \"/repo/Migrations/20240101000000_X.cs\",\n  \"metadataFile\": \"/repo/Migrations/20240101000000_X.Designer.cs\",\n  \"snapshotFile\": \"/repo/Migrations/AppDbModelSnapshot.cs\"\n}\n";
        assert_eq!(
            migration_file(data).as_deref(),
            Some("/repo/Migrations/20240101000000_X.cs")
        );
        assert_eq!(migration_file(""), None);
        assert_eq!(migration_file("not json"), None);
    }

    #[test]
    fn detects_a_missing_tool() {
        assert!(tool_missing(
            "Could not execute because the specified command or file was not found.\n* You misspelled a built-in dotnet command.\n* You intended to execute a .NET program, but dotnet-ef does not exist."
        ));
        assert!(!tool_missing(
            "Build failed. Use dotnet build to see the errors."
        ));
    }
}
