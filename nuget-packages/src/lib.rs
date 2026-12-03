//! NuGet package management for OpenIDEA, after Rider's NuGet tool window:
//! the installed packages of the solution or one project, search across the
//! configured sources, a package's versions, install / update / remove per
//! project, a solution-wide update check, and the package sources.
//!
//! The *NuGet* tool window is a web page (`web/nuget.html`); everything it
//! does goes through `dotnet` ([`cli`], [`runner`]), so `NuGet.Config`
//! (sources and credentials) and Central Package Management work as on the
//! command line. Installed packages are read from the project files
//! ([`discovery`]), without a restore.

pub mod cli;
pub mod discovery;
pub mod model;
pub mod page;
pub mod paths;
pub mod runner;

use openidea_plugin::host::{self, Project};
use openidea_plugin::views::{View, ViewEvent, Viewport, Views};
use openidea_plugin::{Error, Invocation, NotificationAction, NotificationLevel, Plugin, register_plugin};

use model::Solution;
use page::{PageMessage, SignInMessage};
use runner::{CHANNEL, Run};

pub const VIEW: &str = "nuget";
pub const SIGN_IN: &str = "sign-in";
pub const MANAGE: &str = "manage-packages";
pub const MANAGE_SOLUTION: &str = "manage-solution-packages";
pub const SHOW_LOG: &str = "show-log";
const PRERELEASE_KEY: &str = "prerelease";

#[derive(Default)]
pub struct NuGetPlugin {
    state: Option<State>,
    /// The project the page shows next time it says `ready` (`""`: the solution).
    pending_filter: Option<String>,
    /// The source the sign-in dialog is for.
    signing_in: Option<cli::Source>,
}

struct State {
    root: String,
    solution: Solution,
    sdk: Sdk,
    /// The configured package sources, read when first needed.
    sources: Option<Vec<cli::Source>>,
}

/// The .NET SDK the project root resolves (`global.json` applies).
#[derive(Clone, Debug, Default)]
struct Sdk {
    version: String,
    major: u32,
    search: bool,
}

fn project_of(ctx: &Invocation) -> Result<Project, Error> {
    ctx.project()
        .or_else(host::invoking_project)
        .ok_or_else(|| Error::Failed("Open the folder of a .NET solution first.".into()))
}

fn detect_sdk(project: &Project) -> Sdk {
    let args = vec!["--version".to_owned()];
    match runner::query(project, "Checking the .NET SDK", &args) {
        Ok(out) if out.succeeded() => {
            let version = out.stdout.trim().lines().last().unwrap_or("").trim().to_owned();
            Sdk {
                major: cli::sdk_major(&version).unwrap_or(0),
                search: cli::has_package_search(&version),
                version,
            }
        }
        _ => Sdk::default(),
    }
}

impl NuGetPlugin {
    /// The scan of the invoking project, made once and on `refresh`.
    fn state(&mut self, ctx: &Invocation, rescan: bool) -> Result<&mut State, Error> {
        let project = project_of(ctx)?;
        let root = paths::normalize(&project.root()?);
        let stale = self.state.as_ref().is_none_or(|s| s.root != root);
        if stale || rescan {
            let (sdk, sources) = match self.state.take() {
                Some(s) if s.root == root && !s.sdk.version.is_empty() => (s.sdk, s.sources),
                _ => (detect_sdk(&project), None),
            };
            let mut evaluate = |path: &str| {
                // `dotnet msbuild -getItem` exists from SDK 8.
                if sdk.major < 8 {
                    return Vec::new();
                }
                let relative = paths::relative_to(path, &root).to_owned();
                match runner::query(&project, "Evaluating central package versions", &cli::evaluate_central(&relative)) {
                    Ok(out) if out.succeeded() => discovery::parse_evaluated_central(&out.stdout),
                    _ => Vec::new(),
                }
            };
            let solution = {
                let task = host::begin_task("Reading NuGet package references", true);
                task.report(0, None, Some("Reading project files"));
                discovery::discover(&project, &mut evaluate)?
            };
            self.state = Some(State { root, solution, sdk, sources });
        }
        Ok(self.state.as_mut().expect("set above"))
    }

    fn post(&self, message: &str) -> Result<(), Error> {
        host::post_view_message(VIEW, message)
    }
}

impl Plugin for NuGetPlugin {
    fn run_command(&mut self, id: &str, ctx: &Invocation, _arg: Option<&str>) -> Result<Option<String>, Error> {
        match id {
            SHOW_LOG => {
                host::output_reveal(CHANNEL)?;
                Ok(None)
            }
            MANAGE | MANAGE_SOLUTION => {
                let filter = if id == MANAGE {
                    let selected = ctx.selected_paths();
                    let state = self.state(ctx, true)?;
                    selected
                        .iter()
                        .find_map(|s| state.solution.project_at(s))
                        .map(|p| p.path.clone())
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                // An open page switches now; a new one asks with `ready`.
                let _ = self.post(&page::filter_message(&filter));
                self.pending_filter = Some(filter);
                host::reveal_view(VIEW)?;
                Ok(None)
            }
            _ => Err(Error::NotFound(format!("command {id}"))),
        }
    }
}

impl Views for NuGetPlugin {
    fn render(&mut self, view: &str, _viewport: Option<Viewport>, _ctx: &Invocation) -> Result<View, Error> {
        // The tool window is a web page: the IDE never asks it to render.
        Err(Error::NotFound(format!("view {view}")))
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        if view == SIGN_IN {
            return self.handle_sign_in(event, ctx);
        }
        if view != VIEW {
            return Ok(());
        }
        let ViewEvent::Message(text) = event else {
            return Ok(());
        };
        let message: PageMessage =
            serde_json::from_str(&text).map_err(|e| Error::Invalid(format!("NuGet page message: {e}")))?;
        match message {
            PageMessage::Ready => {
                let filter = self.pending_filter.take().unwrap_or_default();
                let prerelease = host::storage::get(PRERELEASE_KEY).ok().flatten().as_deref() == Some("true");
                let state = self.state(ctx, true)?;
                let init = page::init_message(
                    &state.root,
                    &state.solution,
                    &state.sdk.version,
                    state.sdk.search,
                    &filter,
                    prerelease,
                );
                self.post(&init)
            }
            PageMessage::Refresh => {
                let state = self.state(ctx, true)?;
                let projects = page::projects_message(&state.solution);
                self.post(&projects)
            }
            PageMessage::Prerelease { on } => {
                let _ = host::storage::set(PRERELEASE_KEY, if on { "true" } else { "false" });
                Ok(())
            }
            PageMessage::Search { query, prerelease, seq } => self.search(ctx, &query, prerelease, seq),
            PageMessage::Details { id, prerelease, seq } => self.details(ctx, &id, prerelease, seq),
            PageMessage::Install { id, version, projects } => {
                self.change(ctx, &Change::Install { id, version }, &projects)
            }
            PageMessage::Remove { id, projects } => self.change(ctx, &Change::Remove { id }, &projects),
            PageMessage::CheckUpdates { prerelease } => self.check_updates(ctx, prerelease),
            PageMessage::Sources => self.sources(ctx),
            PageMessage::SetSource { name, enabled } => {
                let project = project_of(ctx)?;
                {
                    let verb = if enabled { "Enabling" } else { "Disabling" };
                    let task = host::begin_task(&format!("{verb} package source {name}"), true);
                    let args = cli::set_source_enabled(&name, enabled);
                    let out = runner::run(&Run { project: &project, args: &args, echo: true }, &task, &name)?;
                    if !out.succeeded() && !out.cancelled {
                        notify_failure("The package source was not changed", &out.summary());
                    }
                }
                self.sources(ctx)
            }
            PageMessage::OpenUrl { url } => {
                if url.starts_with("https://") || url.starts_with("http://") {
                    host::open_url(&url)
                } else {
                    Ok(())
                }
            }
            PageMessage::OpenFile { path } => {
                let state = self.state(ctx, false)?;
                let path = paths::normalize(&path);
                if paths::is_within(&path, &state.root) {
                    host::open_editor(&path, None)
                } else {
                    Ok(())
                }
            }
            PageMessage::ShowLog => host::output_reveal(CHANNEL),
            PageMessage::SignIn { source } => {
                let found = self.known_sources(ctx)?.into_iter().find(|s| s.name.eq_ignore_ascii_case(&source));
                match found {
                    Some(source) => {
                        self.signing_in = Some(source);
                        host::reveal_view(SIGN_IN)
                    }
                    None => {
                        notify_failure("Sign in", &format!("{source} is not a package source of this solution."));
                        Ok(())
                    }
                }
            }
        }
    }
}

enum Change {
    Install { id: String, version: String },
    Remove { id: String },
}

impl NuGetPlugin {
    /// The sources of the solution's NuGet.Config files, read once.
    fn known_sources(&mut self, ctx: &Invocation) -> Result<Vec<cli::Source>, Error> {
        let project = project_of(ctx)?;
        let state = self.state(ctx, false)?;
        if let Some(s) = &state.sources {
            return Ok(s.clone());
        }
        let out = runner::query(&project, "Reading package sources", &cli::list_sources())?;
        let sources = if out.succeeded() { cli::parse_sources(&out.stdout) } else { Vec::new() };
        state.sources = Some(sources.clone());
        Ok(sources)
    }

    fn handle_sign_in(&mut self, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        if event.closed() {
            self.signing_in = None;
            return Ok(());
        }
        let ViewEvent::Message(text) = event else {
            return Ok(());
        };
        let message: SignInMessage =
            serde_json::from_str(&text).map_err(|e| Error::Invalid(format!("sign-in message: {e}")))?;
        let post = |m: &str| host::post_view_message(SIGN_IN, m);
        let Some(source) = self.signing_in.clone() else {
            return post(&page::sign_in_result(Some("Open Sign In from the NuGet window again.")));
        };
        match message {
            SignInMessage::Ready => {
                let project = project_of(ctx)?;
                let paths_out = runner::query(&project, "Finding the user NuGet.Config", &cli::config_paths())?;
                post(&page::sign_in_init(&source.name, &source.url, cli::user_config(&paths_out.stdout).as_deref()))
            }
            SignInMessage::CreateToken => {
                if page::is_github_feed(&source.url) {
                    host::open_url(page::GITHUB_TOKEN_URL)
                } else {
                    Ok(())
                }
            }
            SignInMessage::Submit { username, password } => {
                let username = username.trim();
                let password = password.trim();
                if !page::is_credential(username) || !page::is_credential(password) {
                    return post(&page::sign_in_result(Some("Enter the username and the password or token.")));
                }
                let error = self.store_credentials(ctx, &source, username, password)?;
                post(&page::sign_in_result(error.as_deref()))?;
                if error.is_none() {
                    self.signing_in = None;
                    if let Some(state) = self.state.as_mut() {
                        state.sources = None;
                    }
                    let _ = host::post_view_message(VIEW, &page::signed_in_message(&source.name));
                    host::notify(
                        NotificationLevel::Info,
                        "Signed in",
                        &format!("The credentials for {} are saved in your user NuGet.Config.", source.name),
                    );
                }
                Ok(())
            }
        }
    }

    /// Saves the credentials in the user-wide NuGet.Config through `dotnet nuget`;
    /// `Some(why)` when that failed. The password never reaches the Output tab.
    fn store_credentials(
        &mut self,
        ctx: &Invocation,
        source: &cli::Source,
        username: &str,
        password: &str,
    ) -> Result<Option<String>, Error> {
        let project = project_of(ctx)?;
        let paths_out = runner::query(&project, "Finding the user NuGet.Config", &cli::config_paths())?;
        let Some(config) = cli::user_config(&paths_out.stdout) else {
            return Ok(Some("No user-wide NuGet.Config was found (`dotnet nuget config paths`).".to_owned()));
        };
        let title = format!("Saving the credentials for {}", source.name);
        let mut out = runner::query(&project, &title, &cli::store_credentials(&source.name, username, password, &config))?;
        if !out.succeeded() && cli::source_not_in_config(&format!("{}\n{}", out.stdout, out.stderr)) {
            let args = cli::add_source_with_credentials(&source.name, &source.url, username, password, &config);
            out = runner::query(&project, &title, &args)?;
        }
        Ok((!out.succeeded()).then(|| out.summary().replace(password, "***")))
    }

    fn search(&mut self, ctx: &Invocation, query: &str, prerelease: bool, seq: u64) -> Result<(), Error> {
        let project = project_of(ctx)?;
        let state = self.state(ctx, false)?;
        let reply = if !state.sdk.search {
            let found = if state.sdk.version.is_empty() { "none was found" } else { state.sdk.version.as_str() };
            page::search_failed(
                seq,
                &format!("Searching needs the .NET SDK 8.0.200 or later ({found})."),
            )
        } else {
            let args = cli::search(query.trim(), prerelease, 30);
            let out = runner::query(&project, &format!("Searching NuGet for {}", query.trim()), &args)?;
            match cli::parse_search(&out.stdout) {
                Ok((sources, problems)) => page::search_message(seq, &sources, &problems),
                Err(e) if out.succeeded() => page::search_failed(seq, &e),
                Err(_) => page::search_failed(seq, &out.summary()),
            }
        };
        self.post(&reply)
    }

    fn details(&mut self, ctx: &Invocation, id: &str, prerelease: bool, seq: u64) -> Result<(), Error> {
        let project = project_of(ctx)?;
        let state = self.state(ctx, false)?;
        let reply = if !page::is_package_id(id) {
            page::details_failed(seq, id, "Not a package id.")
        } else if !state.sdk.search {
            page::details_failed(seq, id, "Listing versions needs the .NET SDK 8.0.200 or later.")
        } else {
            let sources = match &state.sources {
                Some(s) => s.clone(),
                None => {
                    let out = runner::query(&project, "Reading package sources", &cli::list_sources())?;
                    let read = if out.succeeded() { cli::parse_sources(&out.stdout) } else { Vec::new() };
                    state.sources = Some(read.clone());
                    read
                }
            };
            // One source at a time: a failing source would end an all-source run.
            let names: Vec<Option<String>> = {
                let enabled: Vec<Option<String>> =
                    sources.iter().filter(|s| s.enabled).map(|s| Some(s.name.clone())).collect();
                if enabled.is_empty() { vec![None] } else { enabled }
            };
            let mut found = Vec::new();
            let mut problems = Vec::new();
            for name in &names {
                let args = cli::versions(id, prerelease, name.as_deref());
                let title = match name {
                    Some(n) => format!("Getting the versions of {id} from {n}"),
                    None => format!("Getting the versions of {id}"),
                };
                let out = runner::query(&project, &title, &args)?;
                match cli::parse_search(&out.stdout) {
                    Ok((s, p)) => {
                        found.extend(s);
                        problems.extend(p);
                    }
                    Err(e) => {
                        let why = if out.succeeded() && !out.stdout.contains("Unhandled exception") { e } else { out.summary() };
                        problems.push(match name {
                            Some(n) => format!("{n}: {why}"),
                            None => why,
                        });
                    }
                }
            }
            page::details_message(seq, &cli::details_from(id, &found, problems))
        };
        self.post(&reply)
    }

    /// Installs, updates or removes one package in the chosen projects, one
    /// `dotnet` run each, then reads the projects again.
    fn change(&mut self, ctx: &Invocation, change: &Change, projects: &[String]) -> Result<(), Error> {
        let project = project_of(ctx)?;
        let state = self.state(ctx, false)?;
        let (id, title) = match change {
            Change::Install { id, version } => (id.as_str(), format!("Installing {id} {version}")),
            Change::Remove { id } => (id.as_str(), format!("Removing {id}")),
        };
        let targets: Vec<_> = projects
            .iter()
            .filter_map(|p| state.solution.project(p).cloned())
            .collect();
        let problem = if !page::is_package_id(id) {
            Some("Not a package id.")
        } else if matches!(change, Change::Install { version, .. } if !page::is_version(version)) {
            Some("Choose a version.")
        } else if projects.is_empty() {
            Some("Choose a project.")
        } else if targets.len() != projects.len() {
            Some("A project is no longer in the solution: refresh.")
        } else {
            None
        };
        if let Some(problem) = problem {
            notify_failure(&format!("{title} failed"), problem);
            return self.post(&page::done_message(false));
        }

        let _ = host::output_reveal(CHANNEL);
        let mut failed: Vec<(String, String)> = Vec::new();
        let mut done: Vec<String> = Vec::new();
        let mut cancelled = false;
        // Under Central Package Management one run changes the version for
        // every project that already references the package.
        let mut central_done: Vec<String> = Vec::new();
        {
            let task = host::begin_task(&title, true);
            for (i, target) in targets.iter().enumerate() {
                let central = target
                    .package(id)
                    .filter(|r| r.origin == model::Origin::Central && matches!(change, Change::Install { .. }))
                    .map(|r| r.declared_in.clone());
                if central.as_ref().is_some_and(|c| central_done.contains(c)) {
                    done.push(target.name.clone());
                    continue;
                }
                let relative = paths::relative_to(&target.path, &state.root).to_owned();
                let args = match change {
                    Change::Install { id, version } => cli::add(state.sdk.major, &relative, id, version),
                    Change::Remove { id } => cli::remove(state.sdk.major, &relative, id),
                };
                let step = format!("{} ({}/{})", target.name, i + 1, targets.len());
                let out = runner::run(&Run { project: &project, args: &args, echo: true }, &task, &step)?;
                if out.cancelled {
                    cancelled = true;
                    break;
                }
                if out.succeeded() {
                    done.push(target.name.clone());
                    central_done.extend(central);
                } else {
                    failed.push((target.name.clone(), out.summary()));
                }
            }
        }

        let state = self.state(ctx, true)?;
        let projects_now = page::projects_message(&state.solution);
        self.post(&projects_now)?;
        self.post(&page::done_message(failed.is_empty() && !cancelled))?;

        if cancelled {
            host::notify(NotificationLevel::Warning, &title, "Cancelled.");
        } else if !failed.is_empty() {
            let body = failed
                .iter()
                .map(|(p, e)| format!("{p}: {e}"))
                .collect::<Vec<_>>()
                .join("\n");
            notify_failure(&format!("{title} failed"), &body);
        } else {
            let (heading, body) = match change {
                Change::Install { id, version } => {
                    ("Package installed", format!("{id} {version} in {}.", done.join(", ")))
                }
                Change::Remove { id } => ("Package removed", format!("{id} was removed from {}.", done.join(", "))),
            };
            let _ = host::notify_with_actions(
                NotificationLevel::Info,
                heading,
                &body,
                &[NotificationAction::new("Show Log", SHOW_LOG)],
            );
        }
        Ok(())
    }

    /// `dotnet package list --outdated` for the solution file, else each project.
    fn check_updates(&mut self, ctx: &Invocation, prerelease: bool) -> Result<(), Error> {
        let project = project_of(ctx)?;
        let state = self.state(ctx, false)?;
        let targets: Vec<String> = match &state.solution.solution_file {
            Some(sln) => vec![paths::relative_to(sln, &state.root).to_owned()],
            None => state
                .solution
                .projects
                .iter()
                .map(|p| paths::relative_to(&p.path, &state.root).to_owned())
                .collect(),
        };
        let mut outdated = Vec::new();
        let mut problems: Vec<String> = Vec::new();
        let mut cancelled = false;
        {
            let task = host::begin_task("Checking for package updates", true);
            for (i, target) in targets.iter().enumerate() {
                let args = cli::outdated(state.sdk.major, target, prerelease);
                let step = format!("{target} ({}/{})", i + 1, targets.len());
                let out = runner::run(&Run { project: &project, args: &args, echo: true }, &task, &step)?;
                if out.cancelled {
                    cancelled = true;
                    break;
                }
                match cli::parse_outdated(&out.stdout) {
                    Ok((found, p)) => {
                        outdated.extend(found);
                        problems.extend(p);
                    }
                    Err(e) if out.succeeded() => problems.push(e),
                    Err(_) => problems.push(out.summary()),
                }
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        problems.retain(|p| seen.insert(p.clone()));
        self.post(&page::updates_message(&outdated, &problems, cancelled))
    }

    fn sources(&mut self, ctx: &Invocation) -> Result<(), Error> {
        let project = project_of(ctx)?;
        let out = runner::query(&project, "Reading package sources", &cli::list_sources())?;
        let message = if out.succeeded() {
            let sources = cli::parse_sources(&out.stdout);
            if let Ok(state) = self.state(ctx, false) {
                state.sources = Some(sources.clone());
            }
            page::sources_message(&sources, None)
        } else {
            page::sources_message(&[], Some(&out.summary()))
        };
        self.post(&message)
    }
}

fn notify_failure(title: &str, message: &str) {
    let _ = host::notify_with_actions(
        NotificationLevel::Error,
        title,
        message,
        &[NotificationAction::new("Show Log", SHOW_LOG)],
    );
}

register_plugin!(NuGetPlugin, views);

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::ProcessOutput;
    use openidea_plugin::mock::MockHost;

    const CAPS: &[&str] = &["project.read", "process:dotnet", "storage"];
    const API: &str = "/project/src/Mbs.Api/Mbs.Api.csproj";
    const DATA: &str = "/project/src/Mbs.Data/Mbs.Data.csproj";

    const SEARCH: &str = r#"{"version":2,"problems":[],"searchResult":[
      {"sourceName":"nuget.org","packages":[{"id":"Serilog","latestVersion":"4.4.1","totalDownloads":10,"owners":"serilog","description":"Logging"}]},
      {"sourceName":"Company","problems":[{"text":"Failed to retrieve metadata"}],"packages":[]}]}"#;
    const VERSIONS: &str = r#"{"version":2,"problems":[],"searchResult":[
      {"sourceName":"nuget.org","packages":[
        {"id":"Serilog","version":"4.0.0","description":"Logging"},
        {"id":"Serilog","version":"4.4.1","description":"Logging","projectUrl":"https://serilog.net/"}]}]}"#;

    /// An API using Serilog through Central Package Management, and a data project with Npgsql.
    fn host() -> MockHost {
        let host = MockHost::install().with_capabilities(CAPS);
        host.add_file("Mbs.sln", "");
        host.add_file(
            "Directory.Packages.props",
            r#"<Project><ItemGroup><PackageVersion Include="Serilog" Version="4.0.0" /></ItemGroup></Project>"#,
        );
        host.add_file(
            "src/Mbs.Api/Mbs.Api.csproj",
            r#"<Project Sdk="Microsoft.NET.Sdk.Web"><ItemGroup><PackageReference Include="Serilog" /></ItemGroup></Project>"#,
        );
        host.add_file(
            "src/Mbs.Data/Mbs.Data.csproj",
            r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="Npgsql" Version="8.0.4" /></ItemGroup></Project>"#,
        );
        host.on_process("dotnet", |args, _| {
            let first = |i: usize| args.get(i).map(String::as_str);
            let stdout = match (first(0), first(1)) {
                (Some("--version"), _) => "10.0.203\n",
                (Some("package"), Some("search")) if args.iter().any(|a| a == "Company") => {
                    "Unhandled exception: System.Net.Http.HttpRequestException: Response status code does not indicate success: 401 (Unauthorized).\n   at X.Y()\n"
                }
                (Some("package"), Some("search")) if args.iter().any(|a| a == "--exact-match") => VERSIONS,
                (Some("package"), Some("search")) => SEARCH,
                (Some("nuget"), Some("config")) => "/project/NuGet.Config\n/Users/me/.nuget/NuGet/NuGet.Config\n",
                (Some("nuget"), Some("update")) if args.iter().any(|a| a == "Company") => "Package source \"Company\" was successfully updated.\n",
                (Some("nuget"), Some("update")) => {
                    return Ok(ProcessOutput {
                        status: Some(1),
                        stdout: String::new(),
                        stderr: format!("error: Unable to find any package source(s) matching name: {}.\n", args[3]),
                    });
                }
                (Some("msbuild"), _) => {
                    r#"{"Items":{"PackageVersion":[{"Identity":"Polly","Version":"8.4.0","DefiningProjectFullPath":"/Directory.Packages.props"}]}}"#
                }
                (Some("nuget"), Some("list")) => {
                    "Registered Sources:\n  1.  Company [Enabled]\n      https://nuget.pkg.github.com/acme/index.json\n  2.  nuget.org [Enabled]\n      https://api.nuget.org/v3/index.json\n  3.  Old [Disabled]\n      https://old.example/index.json\n"
                }
                _ => "",
            };
            Ok(ProcessOutput { status: Some(0), stdout: stdout.into(), stderr: String::new() })
        });
        host
    }

    fn send(plugin: &mut NuGetPlugin, host: &MockHost, json: &str) {
        plugin.handle(VIEW, ViewEvent::Message(json.into()), &host.invocation()).unwrap();
    }

    fn posted(host: &MockHost) -> Vec<serde_json::Value> {
        host.view_messages()
            .iter()
            .filter(|(view, _)| view == VIEW)
            .map(|(_, text)| serde_json::from_str(text).unwrap())
            .collect()
    }

    fn last_of(host: &MockHost, kind: &str) -> serde_json::Value {
        posted(host).into_iter().rev().find(|m| m["type"] == kind).unwrap_or_else(|| panic!("no {kind} message"))
    }

    #[test]
    fn ready_lists_projects_with_central_versions() {
        let host = host();
        let mut plugin = NuGetPlugin::default();
        send(&mut plugin, &host, r#"{"type":"ready"}"#);
        let init = last_of(&host, "init");
        assert_eq!(init["sdk"], "10.0.203");
        assert_eq!(init["canSearch"], true);
        assert_eq!(init["solutionFile"], "/project/Mbs.sln");
        assert_eq!(init["projects"][0]["path"], API);
        assert_eq!(init["projects"][0]["packages"][0]["id"], "Serilog");
        assert_eq!(init["projects"][0]["packages"][0]["version"], "4.0.0");
        assert_eq!(init["projects"][0]["packages"][0]["origin"], "central");
        assert_eq!(init["projects"][1]["packages"][0]["version"], "8.0.4");
    }

    #[test]
    fn manage_packages_on_a_project_opens_the_window_on_it() {
        let host = host();
        let mut plugin = NuGetPlugin::default();
        host.select_paths(&["/project/src/Mbs.Data"]);
        plugin.run_command(MANAGE, &host.invocation(), None).unwrap();
        host.select_paths(&[]);
        assert_eq!(host.revealed_views(), [VIEW]);
        send(&mut plugin, &host, r#"{"type":"ready"}"#);
        assert_eq!(last_of(&host, "init")["filter"], DATA);

        plugin.run_command(MANAGE_SOLUTION, &host.invocation(), None).unwrap();
        assert_eq!(last_of(&host, "filter")["project"], "");
    }

    #[test]
    fn search_and_details_answer_with_the_pages_sequence() {
        let host = host();
        let mut plugin = NuGetPlugin::default();
        send(&mut plugin, &host, r#"{"type":"search","query":"seri","seq":7}"#);
        let results = last_of(&host, "searchResults");
        assert_eq!(results["seq"], 7);
        assert_eq!(results["sources"][0]["packages"][0]["latestVersion"], "4.4.1");
        assert_eq!(results["sources"][1]["problem"], "Failed to retrieve metadata");

        send(&mut plugin, &host, r#"{"type":"details","id":"Serilog","prerelease":true,"seq":3}"#);
        let details = last_of(&host, "details");
        assert_eq!(details["seq"], 3);
        assert_eq!(details["details"]["versions"][0]["version"], "4.4.1", "nuget.org answered");
        assert_eq!(details["details"]["projectUrl"], "https://serilog.net/");
        let problem = details["details"]["problems"][0].as_str().unwrap();
        assert!(
            problem.starts_with("Company: Response status code does not indicate success: 401 (Unauthorized)."),
            "{problem}"
        );
        let exact: Vec<_> = host
            .process_runs()
            .into_iter()
            .filter(|r| r.args.iter().any(|a| a == "--exact-match"))
            .collect();
        assert_eq!(exact.len(), 2, "one run per enabled source");
        assert!(exact.iter().all(|r| r.args.contains(&"--prerelease".to_owned())));
    }

    #[test]
    fn installing_runs_dotnet_per_project_and_reads_the_projects_again() {
        let host = host();
        let mut plugin = NuGetPlugin::default();
        send(
            &mut plugin,
            &host,
            &format!(r#"{{"type":"install","id":"Serilog","version":"4.4.1","projects":["{DATA}"]}}"#),
        );
        assert_eq!(last_of(&host, "done")["ok"], true);
        assert!(posted(&host).iter().any(|m| m["type"] == "projects"));
        let output = host.output().get(CHANNEL).cloned().unwrap_or_default();
        assert!(output.contains("> dotnet package add Serilog --version 4.4.1 --project src/Mbs.Data/Mbs.Data.csproj"), "{output}");
        let notes = host.notifications_with_actions();
        assert_eq!(notes.last().unwrap().notification.title, "Package installed");
    }

    #[test]
    fn bad_requests_never_reach_dotnet() {
        let host = host();
        let mut plugin = NuGetPlugin::default();
        send(&mut plugin, &host, &format!(r#"{{"type":"install","id":"--source","version":"1.0","projects":["{DATA}"]}}"#));
        send(&mut plugin, &host, r#"{"type":"remove","id":"Serilog","projects":["/elsewhere/X.csproj"]}"#);
        send(&mut plugin, &host, &format!(r#"{{"type":"install","id":"Serilog","version":"latest","projects":["{DATA}"]}}"#));
        assert!(!host.output().contains_key(CHANNEL), "nothing ran");
        assert_eq!(last_of(&host, "done")["ok"], false);
        send(&mut plugin, &host, r#"{"type":"openUrl","url":"file:///etc/passwd"}"#);
        assert!(host.opened_urls().is_empty());
    }

    #[test]
    fn checks_updates_for_the_solution_and_lists_sources() {
        let host = host();
        let mut plugin = NuGetPlugin::default();
        send(&mut plugin, &host, r#"{"type":"checkUpdates"}"#);
        let output = host.output().get(CHANNEL).cloned().unwrap_or_default();
        assert!(output.contains("> dotnet package list --project Mbs.sln --outdated --format json"), "{output}");
        assert_eq!(last_of(&host, "updates")["cancelled"], false);

        send(&mut plugin, &host, r#"{"type":"sources"}"#);
        let sources = last_of(&host, "sources");
        assert_eq!(sources["sources"][1]["name"], "nuget.org");
        assert_eq!(sources["sources"][2]["enabled"], false);
    }

    #[test]
    fn a_central_version_is_changed_once() {
        let host = host();
        host.add_file(
            "src/Mbs.Data/Mbs.Data.csproj",
            r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="Serilog" /></ItemGroup></Project>"#,
        );
        let mut plugin = NuGetPlugin::default();
        send(
            &mut plugin,
            &host,
            &format!(r#"{{"type":"install","id":"Serilog","version":"4.4.1","projects":["{API}","{DATA}"]}}"#),
        );
        let output = host.output().get(CHANNEL).cloned().unwrap_or_default();
        assert_eq!(output.matches("> dotnet package add").count(), 1, "{output}");
        let notes = host.notifications_with_actions();
        assert_eq!(notes.last().unwrap().notification.body, "Serilog 4.4.1 in Mbs.Api, Mbs.Data.");
    }

    #[test]
    fn central_versions_above_the_root_come_from_msbuild() {
        // The IDE has `src` open; Directory.Packages.props is in the folder above.
        let host = MockHost::install().with_capabilities(CAPS);
        host.add_file(
            "Mbs.Jobs/Mbs.Jobs.csproj",
            r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="Polly" /></ItemGroup></Project>"#,
        );
        host.on_process("dotnet", |args, _| {
            let stdout = match args.first().map(String::as_str) {
                Some("--version") => "10.0.203\n",
                Some("msbuild") => {
                    r#"{"Items":{"PackageVersion":[{"Identity":"Polly","Version":"8.4.0","DefiningProjectFullPath":"/Directory.Packages.props"}]}}"#
                }
                _ => "",
            };
            Ok(ProcessOutput { status: Some(0), stdout: stdout.into(), stderr: String::new() })
        });
        let mut plugin = NuGetPlugin::default();
        send(&mut plugin, &host, r#"{"type":"ready"}"#);
        let init = last_of(&host, "init");
        let polly = &init["projects"][0]["packages"][0];
        assert_eq!(polly["version"], "8.4.0", "{init}");
        assert_eq!(polly["origin"], "central");
        assert_eq!(polly["declaredIn"], "/Directory.Packages.props");
        let msbuild: Vec<_> = host.process_runs().into_iter().filter(|r| r.args.first().is_some_and(|a| a == "msbuild")).collect();
        assert_eq!(msbuild.len(), 1);
        assert_eq!(msbuild[0].args[1], "Mbs.Jobs/Mbs.Jobs.csproj");
    }

    fn dialog(plugin: &mut NuGetPlugin, host: &MockHost, json: &str) {
        plugin.handle(SIGN_IN, ViewEvent::Message(json.into()), &host.invocation()).unwrap();
    }

    fn dialog_posts(host: &MockHost) -> Vec<serde_json::Value> {
        host.view_messages()
            .iter()
            .filter(|(view, _)| view == SIGN_IN)
            .map(|(_, text)| serde_json::from_str(text).unwrap())
            .collect()
    }

    #[test]
    fn signing_in_saves_credentials_in_the_user_config() {
        let host = host();
        let mut plugin = NuGetPlugin::default();
        send(&mut plugin, &host, r#"{"type":"signIn","source":"company"}"#);
        assert_eq!(host.revealed_views(), [SIGN_IN]);
        dialog(&mut plugin, &host, r#"{"type":"ready"}"#);
        let init = dialog_posts(&host).pop().unwrap();
        assert_eq!(init["source"], "Company");
        assert_eq!(init["github"], true);
        assert_eq!(init["userConfig"], "/Users/me/.nuget/NuGet/NuGet.Config");

        dialog(&mut plugin, &host, r#"{"type":"submit","username":"octo","password":" ghp_secret "}"#);
        let run = host.process_runs().into_iter().rfind(|r| r.args.get(1).is_some_and(|a| a == "update")).unwrap();
        assert_eq!(
            run.args,
            [
                "nuget", "update", "source", "Company", "--username", "octo", "--password", "ghp_secret",
                "--store-password-in-clear-text", "--configfile", "/Users/me/.nuget/NuGet/NuGet.Config"
            ]
        );
        assert_eq!(dialog_posts(&host).pop().unwrap()["ok"], true);
        assert_eq!(last_of(&host, "signedIn")["source"], "Company");
        assert!(!host.output().values().any(|o| o.contains("ghp_secret")), "the token is never shown");
        assert!(plugin.signing_in.is_none());

        dialog(&mut plugin, &host, r#"{"type":"createToken"}"#);
        assert!(host.opened_urls().is_empty(), "the dialog is closed: nothing to open");
    }

    #[test]
    fn a_source_missing_from_the_user_config_is_added_there() {
        let host = host();
        let mut plugin = NuGetPlugin::default();
        send(&mut plugin, &host, r#"{"type":"signIn","source":"nuget.org"}"#);
        dialog(&mut plugin, &host, r#"{"type":"createToken"}"#);
        assert!(host.opened_urls().is_empty(), "not a GitHub feed");
        dialog(&mut plugin, &host, r#"{"type":"submit","username":"me","password":"pw"}"#);
        let add = host.process_runs().into_iter().rfind(|r| r.args.get(1).is_some_and(|a| a == "add")).unwrap();
        assert_eq!(&add.args[..6], ["nuget", "add", "source", "https://api.nuget.org/v3/index.json", "--name", "nuget.org"]);
        let bad = r#"{"type":"submit","username":"me","password":"line\nbreak"}"#;
        send(&mut plugin, &host, r#"{"type":"signIn","source":"nuget.org"}"#);
        dialog(&mut plugin, &host, bad);
        assert_eq!(dialog_posts(&host).pop().unwrap()["ok"], false);
        send(&mut plugin, &host, r#"{"type":"signIn","source":"Nope"}"#);
        assert_eq!(host.notifications_with_actions().last().unwrap().notification.title, "Sign in");
    }
}
