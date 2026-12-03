//! Runs `dotnet ef` as a cancellable background task, streaming what it prints
//! into the plugin's Output tab.

use openidea_plugin::Error;
use openidea_plugin::host::{self, Command, Project};

use crate::command_line::EfCommand;
use crate::output::{self, EfOutput};

pub const CHANNEL: &str = "Entity Framework Core";
/// How long one wait for output lasts; each turn also renews the task's budget.
const POLL_MS: u32 = 250;

/// How a run ended.
#[derive(Debug, Default)]
pub struct RunOutcome {
    /// The exit code; `None` when it was killed.
    pub status: Option<i32>,
    pub cancelled: bool,
    /// The `--json` result.
    pub data: String,
    /// The errors EF reported, oldest first.
    pub errors: Vec<String>,
    /// The `dotnet-ef` tool isn't installed.
    pub tool_missing: bool,
}

impl RunOutcome {
    pub fn succeeded(&self) -> bool {
        !self.cancelled && self.status == Some(0)
    }

    /// One line for the failure notification.
    pub fn summary(&self) -> String {
        if self.tool_missing {
            return "The dotnet-ef tool is not installed. Run `dotnet tool install --global dotnet-ef`, \
                    or add it to the solution's local tool manifest."
                .to_owned();
        }
        let line = self
            .errors
            .last()
            .map(String::as_str)
            .unwrap_or("See the Entity Framework Core output for details.");
        let mut line = line.to_owned();
        if line.len() > 400 {
            let mut cut = 400;
            while !line.is_char_boundary(cut) {
                cut -= 1;
            }
            line.truncate(cut);
            line.push('…');
        }
        line
    }
}

/// Runs `dotnet` with the command's arguments in `project`'s root.
pub fn run(project: &Project, title: &str, command: &EfCommand) -> Result<RunOutcome, Error> {
    let _ = host::output_append(CHANNEL, &format!("\n> {}\n", command.display()));
    let _ = host::output_reveal(CHANNEL);

    let task = host::begin_task(title, true);
    task.report(0, None, Some("Starting dotnet ef"));
    let child = host::start_stream(
        &Command::new("dotnet").args(&command.args),
        Some(project),
        None,
    )?;

    let mut stdout = EfOutput::default();
    let mut stderr = EfOutput::default();
    let mut outcome = RunOutcome::default();
    let mut seen = String::new();
    loop {
        let chunk = child.wait(POLL_MS)?;
        for (parser, text) in [(&mut stdout, &chunk.stdout), (&mut stderr, &chunk.stderr)] {
            if !text.is_empty() {
                remember_tail(&mut seen, text);
                let shown = parser.feed(text);
                if !shown.is_empty() {
                    let _ = host::output_append(CHANNEL, &shown);
                }
            }
        }
        if let Some(status) = chunk.status {
            outcome.status = (status >= 0).then_some(status);
            break;
        }
        if !outcome.cancelled && task.is_cancelled() {
            outcome.cancelled = true;
            let _ = child.kill();
            continue;
        }
        let last = if stdout.last_line().is_empty() {
            stderr.last_line()
        } else {
            stdout.last_line()
        };
        task.report(
            0,
            None,
            Some(if last.is_empty() {
                "Running dotnet ef"
            } else {
                last
            }),
        );
    }
    for parser in [&mut stdout, &mut stderr] {
        let shown = parser.finish();
        if !shown.is_empty() {
            let _ = host::output_append(CHANNEL, &shown);
        }
    }

    let end = match (outcome.cancelled, outcome.status) {
        (true, _) => "Cancelled.".to_owned(),
        (false, Some(code)) => format!("Process finished with exit code {code}."),
        (false, None) => "Process was stopped.".to_owned(),
    };
    let _ = host::output_append(CHANNEL, &format!("{end}\n"));

    outcome.data = format!("{}{}", stdout.data(), stderr.data());
    outcome.errors = stdout
        .errors()
        .iter()
        .chain(stderr.errors())
        .cloned()
        .collect();
    outcome.tool_missing = output::tool_missing(&seen);
    Ok(outcome)
}

/// Keeps the last few KiB of raw output, enough to recognise known failures.
fn remember_tail(seen: &mut String, text: &str) {
    const KEEP: usize = 16 << 10;
    seen.push_str(text);
    if seen.len() > 2 * KEEP {
        let mut cut = seen.len() - KEEP;
        while !seen.is_char_boundary(cut) {
            cut += 1;
        }
        seen.drain(..cut);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_prefer_the_last_error() {
        let o = RunOutcome {
            status: Some(1),
            errors: vec!["first".into(), "Build failed.".into()],
            ..Default::default()
        };
        assert_eq!(o.summary(), "Build failed.");
        assert!(!o.succeeded());
        let missing = RunOutcome {
            status: Some(1),
            tool_missing: true,
            ..Default::default()
        };
        assert!(
            missing
                .summary()
                .contains("dotnet tool install --global dotnet-ef")
        );
        let long = RunOutcome {
            errors: vec!["é".repeat(300)],
            ..Default::default()
        };
        assert!(long.summary().ends_with('…') && long.summary().len() <= 404);
    }

    #[test]
    fn keeps_only_the_tail() {
        let mut seen = String::new();
        for _ in 0..100 {
            remember_tail(&mut seen, &"ab".repeat(1000));
        }
        assert!(seen.len() <= 32 << 10);
    }
}
