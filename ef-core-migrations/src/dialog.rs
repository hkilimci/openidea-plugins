//! The conversation with the dialog page (`web/dialog.html`) and the choices it
//! starts with.
//!
//! Page → plugin: `{"type":"ready"}`, `{"type":"preview","options":{…}}`,
//! `{"type":"submit","options":{…}}`, `{"type":"help","topic":"command"|"projects"}`
//! and `{"type":"browse","field":"outputDir","options":{…}}`. Plugin → page:
//! `init` (the solution and the starting options), `preview` (the command line
//! or what's wrong) and `browsed` (the chosen folder or file for a field).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::command_line::EfOptions;
use crate::discovery::KNOWN_PROVIDERS;
use crate::model::{DotnetProject, Operation, ProjectKind, Solution};
use crate::paths;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PageMessage {
    Ready,
    Preview {
        options: EfOptions,
    },
    Submit {
        options: EfOptions,
    },
    /// The `?` button (`command`) or "Your project is not listed? Help" (`projects`).
    Help {
        #[serde(default)]
        topic: String,
    },
    /// A folder or file button next to `field`.
    Browse {
        field: String,
        #[serde(default)]
        options: EfOptions,
    },
}

/// Where the "Your project is not listed?" link goes: how EF finds and builds the DbContext.
pub const PROJECTS_HELP_URL: &str = "https://learn.microsoft.com/ef/core/cli/dbcontext-creation";

/// What a folder or file button picks, and what its value is relative to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowseTarget {
    /// A folder relative to the migrations (or target) project.
    ProjectFolder,
    /// A file relative to the project root, as `--output` is.
    ScriptFile,
}

impl BrowseTarget {
    pub fn of(field: &str) -> Option<BrowseTarget> {
        match field {
            "outputDir" | "entitiesDir" | "contextDir" => Some(Self::ProjectFolder),
            "outputFile" => Some(Self::ScriptFile),
            _ => None,
        }
    }
}

/// The value a field gets for a picked path: relative to `base` when inside it.
pub fn browsed_value(picked: &str, base: &str) -> String {
    let picked = paths::normalize(picked);
    let base = paths::normalize(base);
    if picked == base {
        String::new()
    } else if paths::is_within(&picked, &base) {
        paths::relative_to(&picked, &base).to_owned()
    } else {
        picked
    }
}

/// The `browsed` message.
pub fn browsed_message(field: &str, value: &str) -> String {
    serde_json::json!({ "type": "browsed", "field": field, "value": value }).to_string()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Init<'a> {
    r#type: &'static str,
    operation: Operation,
    root: &'a str,
    solution: &'a Solution,
    /// For each project, the full names of the contexts it can use.
    contexts_by_project: BTreeMap<&'a str, Vec<&'a str>>,
    configurations: Vec<String>,
    /// Scaffold DbContext: the solution's providers first, then the well-known ones.
    providers: Vec<String>,
    /// "Global, 9.0.0", as Rider's *EF Core tools* line.
    tools: &'a str,
    options: &'a EfOptions,
}

/// The `init` message.
pub fn init_message(
    operation: Operation,
    root: &str,
    solution: &Solution,
    tools: &str,
    options: &EfOptions,
) -> String {
    let contexts_by_project = solution
        .projects
        .iter()
        .map(|p| {
            (
                p.path.as_str(),
                solution
                    .contexts_for(&p.path)
                    .iter()
                    .map(|c| c.full_name.as_str())
                    .collect(),
            )
        })
        .collect();
    let mut configurations = vec!["Debug".to_owned(), "Release".to_owned()];
    let chosen = options.build_configuration.trim();
    if !chosen.is_empty() && !configurations.iter().any(|c| c == chosen) {
        configurations.push(chosen.to_owned());
    }
    let mut providers: Vec<String> = Vec::new();
    let referenced = solution.projects.iter().flat_map(|p| p.ef.providers.iter().cloned());
    for p in referenced.chain(KNOWN_PROVIDERS.iter().map(|p| (*p).to_owned())) {
        if !providers.iter().any(|q| q.eq_ignore_ascii_case(&p)) {
            providers.push(p);
        }
    }
    let init = Init {
        r#type: "init",
        operation,
        root,
        solution,
        contexts_by_project,
        configurations,
        providers,
        tools,
        options,
    };
    serde_json::to_string(&init).expect("plain data serializes")
}

/// The `preview` message: the command line, or the problems to fix first.
pub fn preview_message(result: &Result<String, Vec<String>>) -> String {
    let value = match result {
        Ok(line) => serde_json::json!({ "type": "preview", "commandLine": line, "errors": [] }),
        Err(errors) => {
            serde_json::json!({ "type": "preview", "commandLine": null, "errors": errors })
        }
    };
    value.to_string()
}

/// The options a dialog opens with, chosen as Rider does: the project the user
/// right-clicked, else last time's choices, else the project that already has
/// migrations or a DbContext; the startup project is an executable that
/// references it.
pub fn default_options(
    operation: Operation,
    solution: &Solution,
    remembered: Option<&EfOptions>,
    selected: &[String],
) -> EfOptions {
    let remembered = remembered.map(EfOptions::remembered).unwrap_or_default();
    let exists = |path: &str| {
        (!path.is_empty() && solution.project(path).is_some()).then(|| path.to_owned())
    };
    let has_migrations =
        |p: &DotnetProject| solution.migrations.iter().any(|m| m.project == p.path);
    let has_context = |p: &DotnetProject| solution.contexts.iter().any(|c| c.project == p.path);

    // Scaffold DbContext writes into whichever project was right-clicked.
    let selected_project = selected
        .iter()
        .filter_map(|s| solution.project_at(s))
        .find(|p| {
            !operation.uses_context() || has_migrations(p) || has_context(p) || p.ef.runtime
        });
    let migrations_project = selected_project
        .map(|p| p.path.clone())
        .or_else(|| exists(&remembered.migrations_project))
        .or_else(|| {
            solution
                .projects
                .iter()
                .find(|p| has_migrations(p))
                .map(|p| p.path.clone())
        })
        .or_else(|| {
            solution
                .projects
                .iter()
                .find(|p| has_context(p))
                .map(|p| p.path.clone())
        })
        .or_else(|| {
            solution
                .projects
                .iter()
                .find(|p| p.ef.runtime)
                .map(|p| p.path.clone())
        })
        .or_else(|| solution.projects.first().map(|p| p.path.clone()))
        .unwrap_or_default();

    let available = solution.contexts_for(&migrations_project);
    let context = available
        .iter()
        .find(|c| c.full_name == remembered.context)
        .or_else(|| {
            available.iter().find(|c| {
                !solution
                    .migrations_of(&migrations_project, &c.full_name)
                    .is_empty()
            })
        })
        .or_else(|| available.first())
        .map(|c| c.full_name.clone())
        .unwrap_or_default();

    let startup_project = exists(&remembered.startup_project)
        .filter(|_| {
            selected_project.is_none() || remembered.migrations_project == migrations_project
        })
        .or_else(|| startup_for(solution, &migrations_project))
        .unwrap_or_else(|| migrations_project.clone());

    let frameworks = solution
        .project(&startup_project)
        .map(|p| p.target_frameworks.clone())
        .unwrap_or_default();
    let target_framework = if frameworks.contains(&remembered.target_framework) {
        remembered.target_framework.clone()
    } else if frameworks.len() > 1 {
        // EF asks for --framework when the startup project targets several.
        frameworks[0].clone()
    } else {
        String::new()
    };

    // The provider the target or startup project already references.
    let provider = Some(remembered.provider.clone())
        .filter(|p| !p.trim().is_empty())
        .or_else(|| {
            [&migrations_project, &startup_project]
                .into_iter()
                .filter_map(|p| solution.project(p))
                .chain(solution.projects.iter())
                .find_map(|p| p.ef.providers.first().cloned())
        })
        .unwrap_or_default();

    EfOptions {
        migrations_project,
        startup_project,
        context,
        target_framework,
        provider,
        ..remembered
    }
}

/// An executable that references the migrations project, preferring one with
/// the EF design package; else the migrations project itself when it can start.
fn startup_for(solution: &Solution, migrations_project: &str) -> Option<String> {
    let executables: Vec<&DotnetProject> = solution
        .projects
        .iter()
        .filter(|p| {
            p.kind == ProjectKind::Executable && solution.depends_on(&p.path, migrations_project)
        })
        .collect();
    executables
        .iter()
        .find(|p| p.ef.design)
        .or_else(|| executables.first())
        .map(|p| p.path.clone())
        .or_else(|| {
            let own = solution.project(migrations_project)?;
            (own.kind == ProjectKind::Executable || own.ef.design).then(|| own.path.clone())
        })
        .or_else(|| {
            solution
                .projects
                .iter()
                .find(|p| p.kind == ProjectKind::Executable && p.ef.design)
                .map(|p| p.path.clone())
        })
}

/// Storage key of the remembered choices for one IDE project. Scaffold
/// DbContext keeps its own, so scaffolding into a project doesn't change the
/// migrations project the other dialogs open with.
pub fn storage_key(root: &str, operation: Operation) -> String {
    let kind = if operation.uses_context() { "options" } else { "scaffold" };
    format!("{kind}:{}", paths::normalize(root))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DbContextType, EfPackages, Migration};
    use crate::paths;

    const API: &str = "/repo/src/Mbs.Api/Mbs.Api.csproj";
    const JOBS: &str = "/repo/src/Mbs.Jobs/Mbs.Jobs.csproj";
    const DATA: &str = "/repo/src/Mbs.Data/Mbs.Data.csproj";
    const CORE: &str = "/repo/src/Mbs.Core/Mbs.Core.csproj";

    fn project(
        path: &str,
        kind: ProjectKind,
        design: bool,
        refs: &[&str],
        tfms: &[&str],
    ) -> DotnetProject {
        DotnetProject {
            path: path.into(),
            name: paths::stem(path).into(),
            relative_path: paths::relative_to(path, "/repo").into(),
            kind,
            target_frameworks: tfms.iter().map(|t| (*t).to_owned()).collect(),
            ef: EfPackages {
                runtime: true,
                design,
                providers: vec![],
            },
            references: refs.iter().map(|r| (*r).to_owned()).collect(),
            connection_names: vec![],
        }
    }

    fn solution() -> Solution {
        Solution {
            projects: vec![
                project(
                    API,
                    ProjectKind::Executable,
                    true,
                    &[DATA],
                    &["net8.0", "net9.0"],
                ),
                project(CORE, ProjectKind::Library, false, &[], &["net8.0"]),
                project(DATA, ProjectKind::Library, false, &[CORE], &["net8.0"]),
                project(JOBS, ProjectKind::Executable, false, &[DATA], &["net8.0"]),
            ],
            contexts: vec![
                DbContextType {
                    name: "AuditDb".into(),
                    full_name: "Mbs.Core.AuditDb".into(),
                    project: CORE.into(),
                    file: String::new(),
                },
                DbContextType {
                    name: "MbsDbContext".into(),
                    full_name: "Mbs.Data.MbsDbContext".into(),
                    project: DATA.into(),
                    file: String::new(),
                },
            ],
            migrations: vec![Migration::from_id(
                "20240101000000_Initial",
                Some("MbsDbContext".into()),
                DATA.into(),
                String::new(),
            )],
        }
    }

    #[test]
    fn first_time_picks_the_project_with_migrations_and_an_executable_with_design() {
        let o = default_options(Operation::AddMigration, &solution(), None, &[]);
        assert_eq!(o.migrations_project, DATA);
        assert_eq!(
            o.context, "Mbs.Data.MbsDbContext",
            "the context that has migrations"
        );
        assert_eq!(o.startup_project, API);
        assert_eq!(
            o.target_framework, "net8.0",
            "the startup project targets two frameworks"
        );
    }

    #[test]
    fn the_right_clicked_project_wins() {
        let o = default_options(Operation::AddMigration, &solution(), None, &["/repo/src/Mbs.Core".into()]);
        assert_eq!(o.migrations_project, CORE);
        assert_eq!(o.context, "Mbs.Core.AuditDb");
        assert_eq!(o.startup_project, API, "it references Core through Data");
    }

    #[test]
    fn last_choices_are_kept_when_they_still_exist() {
        let last = EfOptions {
            migrations_project: DATA.into(),
            startup_project: JOBS.into(),
            context: "Mbs.Core.AuditDb".into(),
            build_configuration: "Release".into(),
            no_build: true,
            ..EfOptions::default()
        };
        let o = default_options(Operation::AddMigration, &solution(), Some(&last), &[]);
        assert_eq!(
            (o.startup_project.as_str(), o.context.as_str()),
            (JOBS, "Mbs.Core.AuditDb")
        );
        assert_eq!(o.target_framework, "", "Jobs targets one framework");
        assert!(o.no_build);
        let gone = EfOptions {
            startup_project: "/repo/old/Old.csproj".into(),
            ..last
        };
        assert_eq!(
            default_options(Operation::AddMigration, &solution(), Some(&gone), &[]).startup_project,
            API
        );
    }

    #[test]
    fn messages_round_trip() {
        let msg: PageMessage = serde_json::from_str(
            r#"{"type":"submit","options":{"migrationName":"X","noBuild":true}}"#,
        )
        .unwrap();
        assert_eq!(
            msg,
            PageMessage::Submit {
                options: EfOptions {
                    migration_name: "X".into(),
                    no_build: true,
                    ..EfOptions::default()
                }
            }
        );
        assert_eq!(
            serde_json::from_str::<PageMessage>(r#"{"type":"ready"}"#).unwrap(),
            PageMessage::Ready
        );
        let s = solution();
        let init: serde_json::Value = serde_json::from_str(&init_message(
            Operation::UpdateDatabase,
            "/repo",
            &s,
            "Global, 9.0.0",
            &default_options(Operation::UpdateDatabase, &s, None, &[]),
        ))
        .unwrap();
        assert_eq!(init["operation"], "updateDatabase");
        assert_eq!(
            init["contextsByProject"][DATA],
            serde_json::json!(["Mbs.Core.AuditDb", "Mbs.Data.MbsDbContext"])
        );
        assert_eq!(init["solution"]["migrations"][0]["name"], "Initial");
        assert_eq!(init["solution"]["projects"][0]["kind"], "executable");
        assert_eq!(init["tools"], "Global, 9.0.0");
        assert_eq!(init["providers"][0], "Microsoft.EntityFrameworkCore.SqlServer");
        let preview: serde_json::Value =
            serde_json::from_str(&preview_message(&Err(vec!["x".into()]))).unwrap();
        assert_eq!(
            preview,
            serde_json::json!({ "type": "preview", "commandLine": null, "errors": ["x"] })
        );
    }
}
