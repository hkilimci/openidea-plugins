//! Runs `dotnet`. Changes (add, remove, the update check) run as a
//! cancellable background task streaming into the *NuGet* Output tab; queries
//! (search, versions, sources) run quietly and only keep what they print.

use openidea_plugin::Error;
use openidea_plugin::host::{self, Command, Project, Task};

pub const CHANNEL: &str = "NuGet";
/// How long one wait for output lasts; each turn also renews the task's budget.
const POLL_MS: u32 = 250;
/// What a quiet run keeps of each stream.
const MAX_CAPTURE: usize = 8 << 20;

#[derive(Debug, Default)]
pub struct RunOutput {
    /// `None` when it was killed.
    pub status: Option<i32>,
    pub cancelled: bool,
    pub stdout: String,
    pub stderr: String,
}

impl RunOutput {
    pub fn succeeded(&self) -> bool {
        !self.cancelled && self.status == Some(0)
    }

    /// The last error-looking line, for a notification. An unhandled
    /// exception gives its message, not the last line of its stack trace.
    pub fn summary(&self) -> String {
        let text = format!("{}\n{}", self.stdout, self.stderr);
        if let Some(message) = exception_message(&text) {
            return message;
        }
        let line = text
            .lines()
            .map(str::trim)
            .rfind(|l| {
                let lower = l.to_ascii_lowercase();
                lower.starts_with("error") || lower.contains(": error") || lower.contains("error nu")
            })
            .or_else(|| text.lines().map(str::trim).rfind(|l| !l.is_empty()))
            .unwrap_or("See the NuGet output for details.");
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

/// How a run shows itself.
pub struct Run<'a> {
    pub project: &'a Project,
    pub args: &'a [String],
    /// Stream the command and what it prints into the Output tab.
    pub echo: bool,
}

/// Runs `dotnet <args>` in the project root under `task`, reporting `step`.
pub fn run(run: &Run, task: &Task, step: &str) -> Result<RunOutput, Error> {
    if run.echo {
        let shown: Vec<String> = run.args.iter().map(|a| quote(a)).collect();
        let _ = host::output_append(CHANNEL, &format!("\n> dotnet {}\n", shown.join(" ")));
    }
    task.report(0, None, Some(step));
    let child = host::start_stream(&Command::new("dotnet").args(run.args), Some(run.project), None)?;
    let mut out = RunOutput::default();
    loop {
        let chunk = child.wait(POLL_MS)?;
        for (keep, text) in [(&mut out.stdout, &chunk.stdout), (&mut out.stderr, &chunk.stderr)] {
            if text.is_empty() {
                continue;
            }
            if run.echo {
                let _ = host::output_append(CHANNEL, text);
            }
            if keep.len() < MAX_CAPTURE {
                keep.push_str(text);
            }
        }
        if let Some(status) = chunk.status {
            out.status = (status >= 0).then_some(status);
            break;
        }
        if !out.cancelled && task.is_cancelled() {
            out.cancelled = true;
            let _ = child.kill();
            continue;
        }
        task.report(0, None, Some(step));
    }
    if run.echo {
        let end = match (out.cancelled, out.status) {
            (true, _) => "Cancelled.".to_owned(),
            (false, Some(code)) => format!("Process finished with exit code {code}."),
            (false, None) => "Process was stopped.".to_owned(),
        };
        let _ = host::output_append(CHANNEL, &format!("{end}\n"));
    }
    Ok(out)
}

/// Runs a quick query (`dotnet --version`, a search) and keeps what it
/// prints; a progress indicator shows meanwhile.
pub fn query(project: &Project, title: &str, args: &[String]) -> Result<RunOutput, Error> {
    let task = host::begin_task(title, false);
    task.report(0, None, Some(title));
    let out = host::run_captured(&Command::new("dotnet").args(args), Some(project), None, None)?;
    Ok(RunOutput {
        status: out.status,
        cancelled: false,
        stdout: out.stdout,
        stderr: out.stderr,
    })
}

/// `Unhandled exception: System.Net.Http.HttpRequestException: Response status
/// code does not indicate success: 401 (Unauthorized).` → the message, with a
/// hint when the source wants credentials.
fn exception_message(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|l| l.starts_with("Unhandled exception"))?;
    let mut message = line.split_once(':').map_or(line, |(_, m)| m).trim();
    // Drop the exception type: `System.Net.Http.HttpRequestException: …`.
    if let Some((kind, rest)) = message.split_once(": ")
        && !kind.contains(' ')
        && kind.ends_with("Exception")
    {
        message = rest.trim();
    }
    let mut out = message.to_owned();
    if message.contains("401") || message.contains("403") {
        out.push_str(
            " The source needs credentials: add them to NuGet.Config (packageSourceCredentials) \
             or install a NuGet credential provider.",
        );
    }
    Some(out)
}

fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'') {
        return arg.to_owned();
    }
    format!("\"{}\"", arg.replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_prefer_errors() {
        let o = RunOutput {
            status: Some(1),
            stdout: "info : Adding PackageReference\nerror: NU1101: Unable to find package Nope.\ninfo : done\n".into(),
            ..Default::default()
        };
        assert_eq!(o.summary(), "error: NU1101: Unable to find package Nope.");
        let plain = RunOutput { stderr: "Something failed\n".into(), ..Default::default() };
        assert_eq!(plain.summary(), "Something failed");
        assert_eq!(quote("Name With Space"), "\"Name With Space\"");
    }

    #[test]
    fn unhandled_exceptions_give_their_message() {
        let o = RunOutput {
            status: Some(0),
            stdout: "Unhandled exception: System.Net.Http.HttpRequestException: Response status code does not indicate success: 401 (Unauthorized).\n   at System.Net.Http.HttpResponseMessage.EnsureSuccessStatusCode()\n   at System.CommandLine.Invocation.InvocationPipeline.InvokeAsync(ParseResult parseResult, CancellationToken cancellationToken)\n".into(),
            ..Default::default()
        };
        let s = o.summary();
        assert!(s.starts_with("Response status code does not indicate success: 401 (Unauthorized)."), "{s}");
        assert!(s.contains("packageSourceCredentials"));
    }
}
