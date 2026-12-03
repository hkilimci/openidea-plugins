//! Entity Framework Core for OpenIDEA, after Rider's **Tools › Entity
//! Framework Core** actions: Add Migration, Remove Last Migration, Generate SQL
//! Script, Update Database, Drop Database and Scaffold DbContext.
//!
//! A command scans the solution ([`discovery`]), opens its dialog (a web page,
//! `[[contributes.dialogs]]`) with Rider-like defaults ([`dialog`]), and on OK
//! runs `dotnet ef …` ([`command_line`], [`runner`]) as a cancellable
//! background task whose output goes to the *Entity Framework Core* Output tab.

pub mod command_line;
pub mod dialog;
pub mod discovery;
pub mod model;
pub mod output;
pub mod paths;
pub mod runner;

use openidea_plugin::host::{self, Command, Project};
use openidea_plugin::views::{View, ViewEvent, Viewport, Views};
use openidea_plugin::{
    ContentTab, Error, FileDialog, FileFilter, Invocation, NotificationAction, NotificationLevel,
    Plugin, register_plugin,
};

use command_line::EfOptions;
use dialog::{BrowseTarget, PageMessage};
use model::{Operation, Solution};
use runner::{CHANNEL, RunOutcome};

pub const SHOW_OUTPUT: &str = "show-output";

#[derive(Default)]
pub struct EfCorePlugin {
    /// The open dialog's scan of the solution. Lost when the instance is
    /// reclaimed; the dialog then scans again.
    session: Option<Session>,
    /// The EF Core tools line per project root: `dotnet ef --version` runs once.
    tools: Option<(String, String)>,
}

struct Session {
    operation: Operation,
    root: String,
    solution: Solution,
    options: EfOptions,
    tools: String,
}

impl Session {
    fn open(
        operation: Operation,
        project: &Project,
        selected: &[String],
        tools_cache: &mut Option<(String, String)>,
    ) -> Result<Session, Error> {
        let root = project.root()?;
        let (solution, tools) = {
            let task = host::begin_task("Scanning for Entity Framework Core projects", true);
            let solution = discovery::discover(project, &|step| task.report(0, None, Some(step)))?;
            if task.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let tools = match tools_cache {
                Some((r, t)) if *r == root => t.clone(),
                _ => {
                    task.report(0, None, Some("Checking the EF Core tools"));
                    let t = ef_tools(project, &root);
                    *tools_cache = Some((root.clone(), t.clone()));
                    t
                }
            };
            (solution, tools)
        };
        let remembered = host::storage::get(&dialog::storage_key(&root, operation))
            .ok()
            .flatten()
            .and_then(|json| serde_json::from_str::<EfOptions>(&json).ok());
        let options = dialog::default_options(operation, &solution, remembered.as_ref(), selected);
        Ok(Session {
            operation,
            root,
            solution,
            options,
            tools,
        })
    }
}

/// Rider's *EF Core tools* line: `Global, 9.0.0`, `Local, 8.0.4`, or why there is none.
fn ef_tools(project: &Project, root: &str) -> String {
    let local = project
        .read_file(&paths::join(root, ".config/dotnet-tools.json"))
        .is_ok_and(|manifest| manifest.contains("\"dotnet-ef\""));
    let scope = if local { "Local" } else { "Global" };
    let version = Command::new("dotnet").args(["ef", "--version", "--no-color"]);
    match host::run_captured(&version, Some(project), None, None) {
        Ok(out) if out.status == Some(0) => {
            match out
                .stdout
                .lines()
                .map(str::trim)
                .rfind(|l| l.starts_with(|c: char| c.is_ascii_digit()))
            {
                Some(v) => format!("{scope}, {v}"),
                None => scope.to_owned(),
            }
        }
        Ok(_) => "Not installed: dotnet tool install --global dotnet-ef".to_owned(),
        Err(Error::Denied(_)) => "Unknown until running dotnet is allowed".to_owned(),
        Err(_) => "Unknown".to_owned(),
    }
}

fn project_of(ctx: &Invocation) -> Result<Project, Error> {
    ctx.project()
        .or_else(host::invoking_project)
        .ok_or_else(|| Error::Failed("Open the folder of a .NET solution first.".into()))
}

impl Plugin for EfCorePlugin {
    fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        _arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        if id == SHOW_OUTPUT {
            host::output_reveal(CHANNEL)?;
            return Ok(None);
        }
        let operation =
            Operation::from_command(id).ok_or_else(|| Error::NotFound(format!("command {id}")))?;
        let project = project_of(ctx)?;
        let session = Session::open(operation, &project, &ctx.selected_paths(), &mut self.tools)?;
        if session.solution.projects.is_empty() {
            host::notify(
                NotificationLevel::Warning,
                "Entity Framework Core",
                "No .NET projects (.csproj) were found in this project.",
            );
            return Ok(None);
        }
        self.session = Some(session);
        host::reveal_view(operation.dialog())?;
        Ok(None)
    }
}

impl Views for EfCorePlugin {
    fn render(
        &mut self,
        view: &str,
        _viewport: Option<Viewport>,
        _ctx: &Invocation,
    ) -> Result<View, Error> {
        // The dialogs are web pages: the IDE never asks them to render.
        Err(Error::NotFound(format!("view {view}")))
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        let Some(operation) = Operation::from_dialog(view) else {
            return Ok(());
        };
        if event.closed() {
            if self
                .session
                .as_ref()
                .is_some_and(|s| s.operation == operation)
            {
                self.session = None;
            }
            return Ok(());
        }
        let ViewEvent::Message(text) = event else {
            return Ok(());
        };
        let message: PageMessage = serde_json::from_str(&text)
            .map_err(|e| Error::Invalid(format!("dialog message: {e}")))?;
        match message {
            PageMessage::Ready => {
                let session = self.session_for(operation, ctx)?;
                let init = dialog::init_message(
                    operation,
                    &session.root,
                    &session.solution,
                    &session.tools,
                    &session.options,
                );
                host::post_view_message(view, &init)
            }
            PageMessage::Preview { options } => {
                let session = self.session_for(operation, ctx)?;
                let result =
                    command_line::build(operation, &options, &session.solution, &session.root)
                        .map(|c| c.display());
                host::post_view_message(view, &dialog::preview_message(&result))
            }
            PageMessage::Submit { options } => {
                let project = project_of(ctx)?;
                self.session_for(operation, ctx)?;
                let session = self.session.take().expect("just opened");
                if let Err(e) = execute(operation, &session, &options, &project)
                    && e != Error::Cancelled
                {
                    notify_failure(operation, &e.to_string());
                }
                Ok(())
            }
            PageMessage::Help { topic } => host::open_url(if topic == "projects" {
                dialog::PROJECTS_HELP_URL
            } else {
                operation.help_url()
            }),
            PageMessage::Browse { field, options } => {
                let Some(target) = BrowseTarget::of(&field) else {
                    return Ok(());
                };
                let session = self.session_for(operation, ctx)?;
                let project_dir = session
                    .solution
                    .project(&options.migrations_project)
                    .map_or_else(|| session.root.clone(), |p| p.directory().to_owned());
                let (picked, base) = match target {
                    BrowseTarget::ProjectFolder => (
                        host::pick_directory("Choose a folder", Some(&project_dir))?,
                        project_dir,
                    ),
                    BrowseTarget::ScriptFile => {
                        let name = paths::stem(options.output_file.trim());
                        let dialog = FileDialog {
                            save: true,
                            name: Some(if name.is_empty() {
                                "script.sql".to_owned()
                            } else {
                                format!("{name}.sql")
                            }),
                            filters: vec![FileFilter {
                                name: "SQL script".into(),
                                extensions: vec!["sql".into()],
                            }],
                        };
                        (
                            host::pick_file("Save the SQL script as", &dialog)?,
                            session.root.clone(),
                        )
                    }
                };
                match picked {
                    Some(path) => host::post_view_message(
                        view,
                        &dialog::browsed_message(&field, &dialog::browsed_value(&path, &base)),
                    ),
                    None => Ok(()),
                }
            }
        }
    }
}

impl EfCorePlugin {
    /// The open dialog's session, scanning again when the instance was reclaimed meanwhile.
    fn session_for(&mut self, operation: Operation, ctx: &Invocation) -> Result<&Session, Error> {
        if !self
            .session
            .as_ref()
            .is_some_and(|s| s.operation == operation)
        {
            let project = project_of(ctx)?;
            self.session = Some(Session::open(
                operation,
                &project,
                &ctx.selected_paths(),
                &mut self.tools,
            )?);
        }
        Ok(self.session.as_ref().expect("set above"))
    }
}

/// Runs the operation and tells the user how it went.
fn execute(
    operation: Operation,
    session: &Session,
    options: &EfOptions,
    project: &Project,
) -> Result<(), Error> {
    let command = match command_line::build(operation, options, &session.solution, &session.root)
    {
        Ok(c) => c,
        Err(errors) => {
            notify_failure(operation, &errors.join(" "));
            return Ok(());
        }
    };
    if operation == Operation::DropDatabase && !options.dry_run && !confirm_drop(session, options)?
    {
        return Ok(());
    }
    if let Ok(json) = serde_json::to_string(&options.remembered()) {
        let _ = host::storage::set(&dialog::storage_key(&session.root, operation), &json);
    }

    // What is about to go, before it is gone.
    let last_migration = session
        .solution
        .migrations_of(&options.migrations_project, &options.context)
        .last()
        .map(|m| m.name.clone());
    let title = match operation {
        Operation::AddMigration => format!("Adding migration {}", options.migration_name.trim()),
        Operation::RemoveMigration => "Removing the last migration".to_owned(),
        Operation::GenerateScript => "Generating the SQL script".to_owned(),
        Operation::UpdateDatabase => "Updating the database".to_owned(),
        Operation::DropDatabase if options.dry_run => {
            "Checking which database would be dropped".to_owned()
        }
        Operation::DropDatabase => "Dropping the database".to_owned(),
        Operation::ScaffoldDbContext => "Scaffolding the DbContext".to_owned(),
    };
    let outcome = runner::run(project, &title, &command)?;
    report(
        operation,
        options,
        session,
        last_migration.as_deref(),
        &outcome,
    );
    Ok(())
}

/// The last word before `dotnet ef database drop --force`.
fn confirm_drop(session: &Session, options: &EfOptions) -> Result<bool, Error> {
    let context = session
        .solution
        .context(&options.context)
        .map_or("the DbContext", |c| c.name.as_str());
    let startup = session
        .solution
        .project(&options.startup_project)
        .map_or("the startup project", |p| p.name.as_str());
    host::confirm(
        "Drop Database",
        &format!(
            "Drop the database {context} connects to with the configuration of {startup}? \
             All of its data is deleted, and this cannot be undone."
        ),
    )
}

fn project_name(session: &Session, options: &EfOptions) -> String {
    session
        .solution
        .project(&options.migrations_project)
        .map_or_else(|| "the project".to_owned(), |p| p.name.clone())
}

fn report(
    operation: Operation,
    options: &EfOptions,
    session: &Session,
    last_migration: Option<&str>,
    outcome: &RunOutcome,
) {
    if outcome.cancelled {
        host::notify(NotificationLevel::Warning, operation.title(), "Cancelled.");
        return;
    }
    if !outcome.succeeded() {
        let _ = host::output_reveal(CHANNEL);
        notify_failure(operation, &outcome.summary());
        return;
    }
    let project_name = project_name(session, options);
    let (title, body) = match operation {
        Operation::AddMigration => {
            if host::setting_bool("openMigrationAfterAdd").unwrap_or(true)
                && let Some(file) = output::migration_file(&outcome.data)
            {
                let _ = host::open_editor(&file, None);
            }
            (
                "Migration added",
                format!(
                    "'{}' was added to {project_name}.",
                    options.migration_name.trim()
                ),
            )
        }
        Operation::RemoveMigration => (
            "Migration removed",
            match last_migration {
                Some(name) => format!("'{name}' was removed from {project_name}."),
                None => format!("The last migration was removed from {project_name}."),
            },
        ),
        Operation::GenerateScript => ("SQL script generated", show_script(options, session, outcome)),
        Operation::UpdateDatabase => (
            "Database updated",
            match options.target_migration.trim() {
                "" => "The database is up to date with the latest migration.".to_owned(),
                "0" => "All migrations were reverted.".to_owned(),
                target => format!(
                    "The database was migrated to '{}'.",
                    model::migration_name(target)
                ),
            },
        ),
        Operation::DropDatabase if options.dry_run => {
            let _ = host::output_reveal(CHANNEL);
            (
                "Dry run finished",
                "Nothing was dropped: the output shows which database would be.".to_owned(),
            )
        }
        Operation::DropDatabase => ("Database dropped", "The database was dropped.".to_owned()),
        Operation::ScaffoldDbContext => {
            if let Some(file) = output::context_file(&outcome.data) {
                let _ = host::open_editor(&file, None);
            }
            let name = options.context_name.trim();
            (
                "DbContext scaffolded",
                if name.is_empty() {
                    format!("The DbContext and entity types were generated in {project_name}.")
                } else {
                    format!("'{name}' and its entity types were generated in {project_name}.")
                },
            )
        }
    };
    let _ = host::notify_with_actions(
        NotificationLevel::Info,
        title,
        &body,
        &[NotificationAction::new("Show Output", SHOW_OUTPUT)],
    );
}

/// Opens the generated script: the `--output` file, or the script EF printed
/// in an editor tab. Returns the notification text.
fn show_script(options: &EfOptions, session: &Session, outcome: &RunOutcome) -> String {
    let file = options.output_file.trim();
    if !file.is_empty() {
        let path = if file.starts_with('/') || file.get(1..2) == Some(":") {
            paths::normalize(file)
        } else {
            paths::join(&session.root, file)
        };
        let _ = host::open_editor(&path, None);
        return format!("The script was written to {file}.");
    }
    let tab = ContentTab {
        key: "ef-core-script".into(),
        title: "Migration script.sql".into(),
        file_name: Some("script.sql".into()),
        language: Some("sql".into()),
        content: outcome.data.clone(),
        read_only: false,
        actions: Vec::new(),
    };
    if host::open_content_tab(&tab).is_ok() {
        "The script is open in an editor tab.".to_owned()
    } else {
        let _ = host::output_append(CHANNEL, &outcome.data);
        let _ = host::output_reveal(CHANNEL);
        "The script is in the Entity Framework Core output.".to_owned()
    }
}

fn notify_failure(operation: Operation, message: &str) {
    let title = format!("{} failed", operation.title());
    let _ = host::notify_with_actions(
        NotificationLevel::Error,
        &title,
        message,
        &[NotificationAction::new("Show Output", SHOW_OUTPUT)],
    );
}

register_plugin!(EfCorePlugin, views);

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    const CAPS: &[&str] = &["project.read", "storage", "process:dotnet"];

    const API_CSPROJ: &str = r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Microsoft.EntityFrameworkCore.Design" Version="8.0.4" />
    <ProjectReference Include="..\Mbs.Data\Mbs.Data.csproj" />
  </ItemGroup>
</Project>"#;
    const DATA_CSPROJ: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup>
  <ItemGroup><PackageReference Include="Oracle.EntityFrameworkCore" Version="8.23.40" /></ItemGroup>
</Project>"#;

    /// A solution with an API, a data project holding `MbsDbContext` and one migration.
    fn host() -> MockHost {
        let host = MockHost::install().with_capabilities(CAPS);
        host.add_file("src/Mbs.Api/Mbs.Api.csproj", API_CSPROJ);
        host.add_file("src/Mbs.Data/Mbs.Data.csproj", DATA_CSPROJ);
        host.add_file(
            "src/Mbs.Data/MbsDbContext.cs",
            "namespace Mbs.Data;\n\npublic class MbsDbContext : DbContext\n{\n}\n",
        );
        host.on_search(|query, _limit| {
            use openidea_plugin::{Location, Position, Range, TextMatch, TextSearch};
            let hit = |path: &str, line: &str| TextMatch {
                location: Location {
                    path: path.into(),
                    range: Range {
                        start: Position {
                            line: 0,
                            character: 0,
                        },
                        end: Position {
                            line: 0,
                            character: 1,
                        },
                    },
                },
                line: line.into(),
            };
            let migration = "/project/src/Mbs.Data/Migrations/20240101000000_Initial.Designer.cs";
            let matches = if query.pattern.starts_with(r"\bclass\s+\w+.*(DbContext") {
                vec![hit(
                    "/project/src/Mbs.Data/MbsDbContext.cs",
                    "public class MbsDbContext : DbContext",
                )]
            } else if query.pattern.starts_with("Migration") {
                vec![hit(
                    migration,
                    r#"    [Migration("20240101000000_Initial")]"#,
                )]
            } else if query.pattern.starts_with("DbContext") {
                vec![hit(migration, "    [DbContext(typeof(MbsDbContext))]")]
            } else {
                vec![]
            };
            Ok(TextSearch {
                matches,
                limit_hit: false,
            })
        });
        host
    }

    fn opened(host: &MockHost, command: &str) -> EfCorePlugin {
        let mut plugin = EfCorePlugin::default();
        plugin
            .run_command(command, &host.invocation(), None)
            .unwrap();
        plugin
    }

    fn message(plugin: &mut EfCorePlugin, host: &MockHost, view: &str, json: &str) {
        plugin
            .handle(view, ViewEvent::Message(json.into()), &host.invocation())
            .unwrap();
    }

    fn last_posted(host: &MockHost) -> serde_json::Value {
        let (_, text) = host
            .view_messages()
            .last()
            .cloned()
            .expect("a message to the page");
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn add_migration_opens_its_dialog_with_rider_like_defaults() {
        let host = host();
        let mut plugin = opened(&host, "add-migration");
        assert_eq!(host.revealed_views(), ["add-migration-dialog"]);

        message(
            &mut plugin,
            &host,
            "add-migration-dialog",
            r#"{"type":"ready"}"#,
        );
        let init = last_posted(&host);
        assert_eq!(init["type"], "init");
        assert_eq!(
            init["options"]["migrationsProject"],
            "/project/src/Mbs.Data/Mbs.Data.csproj"
        );
        assert_eq!(
            init["options"]["startupProject"],
            "/project/src/Mbs.Api/Mbs.Api.csproj"
        );
        assert_eq!(init["options"]["context"], "Mbs.Data.MbsDbContext");
        assert_eq!(
            init["solution"]["migrations"][0]["id"],
            "20240101000000_Initial"
        );
    }

    #[test]
    fn the_preview_shows_the_command_or_what_is_wrong() {
        let host = host();
        let mut plugin = opened(&host, "add-migration");
        let base = r#""migrationsProject":"/project/src/Mbs.Data/Mbs.Data.csproj","startupProject":"/project/src/Mbs.Api/Mbs.Api.csproj","context":"Mbs.Data.MbsDbContext""#;
        message(
            &mut plugin,
            &host,
            "add-migration-dialog",
            &format!(r#"{{"type":"preview","options":{{{base},"migrationName":"Initial"}}}}"#),
        );
        assert_eq!(
            last_posted(&host)["errors"][0],
            "A migration named 'Initial' already exists."
        );
        message(
            &mut plugin,
            &host,
            "add-migration-dialog",
            &format!(r#"{{"type":"preview","options":{{{base},"migrationName":"AddMeters"}}}}"#),
        );
        assert_eq!(
            last_posted(&host)["commandLine"],
            "dotnet ef migrations add AddMeters --project src/Mbs.Data/Mbs.Data.csproj --startup-project \
             src/Mbs.Api/Mbs.Api.csproj --context Mbs.Data.MbsDbContext --json --no-color --prefix-output"
        );
    }

    #[test]
    fn submitting_runs_dotnet_ef_and_remembers_the_choices() {
        let host = host();
        let mut plugin = opened(&host, "update-database");
        message(
            &mut plugin,
            &host,
            "update-database-dialog",
            r#"{"type":"submit","options":{"migrationsProject":"/project/src/Mbs.Data/Mbs.Data.csproj","startupProject":"/project/src/Mbs.Api/Mbs.Api.csproj","context":"Mbs.Data.MbsDbContext","targetMigration":"20240101000000_Initial","customConnection":true,"connection":"User Id=mbs;Password=secret"}}"#,
        );
        let output = host.output().get(CHANNEL).cloned().unwrap_or_default();
        assert!(output.contains("> dotnet ef database update 20240101000000_Initial --project src/Mbs.Data/Mbs.Data.csproj"), "{output}");
        assert!(
            output.contains("--connection \"***\""),
            "the connection string is masked: {output}"
        );
        assert!(!output.contains("secret"));
        assert!(
            output.contains("Process finished with exit code 0."),
            "{output}"
        );

        let saved = host
            .storage()
            .get("options:/project")
            .cloned()
            .expect("remembered");
        assert!(
            saved.contains("Mbs.Api.csproj") && !saved.contains("secret"),
            "{saved}"
        );
        let notes = host.notifications_with_actions();
        assert_eq!(
            notes.last().map(|n| n.notification.title.as_str()),
            Some("Database updated"),
            "{notes:?}"
        );
        assert!(plugin.session.is_none());
    }

    #[test]
    fn invalid_submissions_are_reported_without_running() {
        let host = host();
        let mut plugin = opened(&host, "add-migration");
        message(
            &mut plugin,
            &host,
            "add-migration-dialog",
            r#"{"type":"submit","options":{"migrationName":"bad name"}}"#,
        );
        assert!(!host.output().contains_key(CHANNEL), "nothing ran");
        let notes = host.notifications_with_actions();
        assert_eq!(
            notes.last().map(|n| n.notification.title.as_str()),
            Some("Add Migration failed")
        );
    }

    #[test]
    fn a_reclaimed_instance_scans_again_when_the_page_asks() {
        let host = host();
        let mut plugin = EfCorePlugin::default();
        message(
            &mut plugin,
            &host,
            "remove-migration-dialog",
            r#"{"type":"ready"}"#,
        );
        assert_eq!(last_posted(&host)["operation"], "removeMigration");
    }

    #[test]
    fn closing_the_dialog_forgets_the_scan() {
        let host = host();
        let mut plugin = opened(&host, "remove-migration");
        let closed = ViewEvent::Other {
            kind: "closed".into(),
            data: "{}".into(),
        };
        plugin
            .handle("remove-migration-dialog", closed, &host.invocation())
            .unwrap();
        assert!(plugin.session.is_none());
    }

    #[test]
    fn running_dotnet_needs_its_capability() {
        let host = host().with_capabilities(&["project.read", "storage"]);
        let mut plugin = opened(&host, "remove-migration");
        message(
            &mut plugin,
            &host,
            "remove-migration-dialog",
            r#"{"type":"submit","options":{"migrationsProject":"/project/src/Mbs.Data/Mbs.Data.csproj","startupProject":"/project/src/Mbs.Api/Mbs.Api.csproj"}}"#,
        );
        let notes = host.notifications_with_actions();
        let last = notes.last().expect("a failure notice");
        assert_eq!(last.notification.title, "Remove Last Migration failed");
        assert!(
            last.notification.body.contains("process:dotnet"),
            "{}",
            last.notification.body
        );
    }

    const PROJECTS: &str = r#""migrationsProject":"/project/src/Mbs.Data/Mbs.Data.csproj","startupProject":"/project/src/Mbs.Api/Mbs.Api.csproj","context":"Mbs.Data.MbsDbContext""#;

    #[test]
    fn every_rider_action_opens_its_dialog() {
        for operation in Operation::ALL {
            let host = host();
            let mut plugin = opened(&host, operation.command());
            assert_eq!(host.revealed_views(), [operation.dialog()]);
            message(&mut plugin, &host, operation.dialog(), r#"{"type":"ready"}"#);
            assert_eq!(
                last_posted(&host)["operation"],
                serde_json::to_value(operation).unwrap()
            );
        }
    }

    #[test]
    fn the_tools_line_comes_from_dotnet_ef_version_once() {
        let host = host();
        host.on_process("dotnet", |args, _| {
            assert_eq!(args, ["ef", "--version", "--no-color"]);
            Ok(openidea_plugin::ProcessOutput {
                status: Some(0),
                stdout: "Entity Framework Core .NET Command-line Tools\n9.0.0\n".into(),
                stderr: String::new(),
            })
        });
        host.add_file(
            ".config/dotnet-tools.json",
            r#"{"version":1,"tools":{"dotnet-ef":{"version":"9.0.0","commands":["dotnet-ef"]}}}"#,
        );
        let mut plugin = opened(&host, "add-migration");
        message(&mut plugin, &host, "add-migration-dialog", r#"{"type":"ready"}"#);
        assert_eq!(last_posted(&host)["tools"], "Local, 9.0.0");
        plugin.session = None;
        message(&mut plugin, &host, "add-migration-dialog", r#"{"type":"ready"}"#);
        let versions = host
            .process_runs()
            .iter()
            .filter(|r| r.args.iter().any(|a| a == "--version"))
            .count();
        assert_eq!(versions, 1, "cached for the project");
    }

    #[test]
    fn drop_database_runs_only_after_confirmation() {
        let host = host();
        let mut plugin = opened(&host, "drop-database");
        let submit = format!(r#"{{"type":"submit","options":{{{PROJECTS}}}}}"#);
        message(&mut plugin, &host, "drop-database-dialog", &submit);
        assert!(!host.output().contains_key(CHANNEL), "declined: nothing ran");

        let mut plugin = opened(&host, "drop-database");
        host.answer_next_prompt(Some(&["ok"]));
        message(&mut plugin, &host, "drop-database-dialog", &submit);
        let output = host.output().get(CHANNEL).cloned().unwrap_or_default();
        assert!(output.contains("> dotnet ef database drop --project"), "{output}");
        assert!(output.contains("--force"), "{output}");
    }

    #[test]
    fn a_script_without_an_output_file_opens_in_a_tab() {
        let host = host();
        let mut plugin = opened(&host, "generate-script");
        message(
            &mut plugin,
            &host,
            "generate-script-dialog",
            &format!(r#"{{"type":"submit","options":{{{PROJECTS},"idempotent":true}}}}"#),
        );
        let output = host.output().get(CHANNEL).cloned().unwrap_or_default();
        assert!(
            output.contains("> dotnet ef migrations script --project src/Mbs.Data/Mbs.Data.csproj"),
            "{output}"
        );
        assert!(output.contains("--idempotent"), "{output}");
        let notes = host.notifications_with_actions();
        let last = notes.last().expect("a notification");
        assert_eq!(last.notification.title, "SQL script generated");
    }

    #[test]
    fn help_opens_the_ef_core_docs() {
        let host = host();
        let mut plugin = opened(&host, "scaffold-dbcontext");
        message(&mut plugin, &host, "scaffold-dbcontext-dialog", r#"{"type":"help"}"#);
        message(
            &mut plugin,
            &host,
            "scaffold-dbcontext-dialog",
            r#"{"type":"help","topic":"projects"}"#,
        );
        assert_eq!(
            host.opened_urls(),
            [
                Operation::ScaffoldDbContext.help_url(),
                dialog::PROJECTS_HELP_URL
            ]
        );
    }

    #[test]
    fn scaffold_remembers_its_choices_apart() {
        let host = host();
        let mut plugin = opened(&host, "scaffold-dbcontext");
        message(
            &mut plugin,
            &host,
            "scaffold-dbcontext-dialog",
            &format!(
                r#"{{"type":"submit","options":{{{PROJECTS},"connection":"Name=ConnectionStrings:Legacy","provider":"Oracle.EntityFrameworkCore","entitiesDir":"Legacy"}}}}"#
            ),
        );
        let output = host.output().get(CHANNEL).cloned().unwrap_or_default();
        assert!(
            output.contains(
                "> dotnet ef dbcontext scaffold Name=ConnectionStrings:Legacy Oracle.EntityFrameworkCore"
            ),
            "{output}"
        );
        let storage = host.storage();
        assert!(storage.contains_key("scaffold:/project"));
        assert!(!storage.contains_key("options:/project"));
        assert!(
            !storage["scaffold:/project"].contains("ConnectionStrings"),
            "no connection"
        );
    }

    #[test]
    fn finds_mbs_style_contexts_over_several_lines_and_from_package_bases() {
        use openidea_plugin::{Location, Position, Range, TextMatch, TextSearch};
        let host = MockHost::install().with_capabilities(CAPS);
        host.add_file("src/Mbs.Infrastructure/Mbs.Infrastructure.csproj", DATA_CSPROJ);
        let app = "/project/src/Mbs.Infrastructure/Data/ApplicationDbContext.cs";
        let app_text = "namespace Mbs.Infrastructure.Data;\n\npublic class ApplicationDbContext(\n    DbContextOptions<ApplicationDbContext> options,\n    IUserContext<long> user)\n    : AnatolioDbContext(options, user)\n{\n}\n";
        host.add_file("src/Mbs.Infrastructure/Data/ApplicationDbContext.cs", app_text);
        let import = "/project/src/Mbs.Infrastructure/Data/ImportMongoDbContext.cs";
        let import_line = "public class ImportMongoDbContext(DbContextOptions<ImportMongoDbContext> options) : AnatolioDbContextBase(options)";
        host.add_file(
            "src/Mbs.Infrastructure/Data/ImportMongoDbContext.cs",
            &format!("namespace Mbs.Infrastructure.Data;\n\n{import_line}\n{{\n}}\n"),
        );
        host.on_search(move |query, _| {
            let hit = |path: &str, line: u32, text: &str| TextMatch {
                location: Location {
                    path: path.into(),
                    range: Range {
                        start: Position { line, character: 0 },
                        end: Position { line, character: 1 },
                    },
                },
                line: text.into(),
            };
            let matches = if query.pattern.starts_with(r"\bclass\s+\w+.*(DbContext") {
                vec![
                    hit(app, 2, "public class ApplicationDbContext("),
                    hit(import, 2, import_line),
                ]
            } else if query.pattern.starts_with(r"(^\s*|\)\s*):\s*(global::)?([\w.]+\.)?\w*(DbContext") {
                vec![hit(app, 5, "    : AnatolioDbContext(options, user)"), hit(import, 2, import_line)]
            } else {
                vec![]
            };
            Ok(TextSearch {
                matches,
                limit_hit: false,
            })
        });
        let mut plugin = opened(&host, "add-migration");
        message(&mut plugin, &host, "add-migration-dialog", r#"{"type":"ready"}"#);
        let init = last_posted(&host);
        assert_eq!(
            init["contextsByProject"]["/project/src/Mbs.Infrastructure/Mbs.Infrastructure.csproj"],
            serde_json::json!([
                "Mbs.Infrastructure.Data.ApplicationDbContext",
                "Mbs.Infrastructure.Data.ImportMongoDbContext"
            ])
        );
    }
}
