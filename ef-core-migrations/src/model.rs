//! The domain: a .NET solution as EF Core's design-time tools see it.
//!
//! - A [`DotnetProject`] is one `.csproj`. The *migrations project* holds the
//!   migrations (`--project`); the *startup project* is built and run so EF can
//!   read the app's configuration (`--startup-project`).
//! - A [`DbContextType`] is a non-abstract class deriving from `DbContext`.
//! - A [`Migration`] is a `[Migration("<id>")]` class, tied to its context by
//!   `[DbContext(typeof(...))]` in the same `.Designer.cs` file.
//!
//! Everything here is plain data: discovery fills it, the dialog edits a
//! selection over it, and the command line is built from that selection.

use serde::Serialize;

use crate::paths;

/// How the project is built: only executables can be the startup project of
/// a typical app, though EF accepts any project.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProjectKind {
    #[default]
    Library,
    Executable,
}

/// Which EF Core packages the project references directly.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EfPackages {
    /// Any `*EntityFrameworkCore*` package (a provider, the core library…).
    pub runtime: bool,
    /// `Microsoft.EntityFrameworkCore.Design` or `.Tools`: needed by the startup project.
    pub design: bool,
    /// The database providers it references (`Npgsql.EntityFrameworkCore.PostgreSQL`…),
    /// what Scaffold DbContext offers first.
    pub providers: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DotnetProject {
    /// Absolute path of the `.csproj`, `/`-separated.
    pub path: String,
    /// The file name without `.csproj`, as Solution Explorer shows it.
    pub name: String,
    /// Path relative to the IDE project root, for display.
    pub relative_path: String,
    pub kind: ProjectKind,
    /// `<TargetFramework>` or `<TargetFrameworks>`; empty when inherited
    /// (Directory.Build.props), in which case EF picks it.
    pub target_frameworks: Vec<String>,
    pub ef: EfPackages,
    /// Absolute paths of the `<ProjectReference>`s.
    pub references: Vec<String>,
    /// The keys of `ConnectionStrings` in the project's `appsettings*.json`:
    /// only names, offered as `Name=ConnectionStrings:<key>`. Values are never read out.
    pub connection_names: Vec<String>,
}

impl DotnetProject {
    pub fn directory(&self) -> &str {
        paths::parent(&self.path)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DbContextType {
    /// `MbsDbContext`
    pub name: String,
    /// `Mbs.Data.MbsDbContext`, or the bare name when the file has no namespace.
    pub full_name: String,
    /// The `.csproj` that compiles it.
    pub project: String,
    pub file: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Migration {
    /// `20240115093000_AddTransformers`: the timestamp orders migrations.
    pub id: String,
    /// `AddTransformers`
    pub name: String,
    /// What `[DbContext(typeof(...))]` names, as written; `None` without the attribute.
    pub context: Option<String>,
    /// The `.csproj` that compiles it (the migrations project).
    pub project: String,
    pub file: String,
}

impl Migration {
    pub fn from_id(id: &str, context: Option<String>, project: String, file: String) -> Self {
        Self {
            id: id.to_owned(),
            name: migration_name(id).to_owned(),
            context,
            project,
            file,
        }
    }

    /// Whether `[DbContext(typeof(X))]` names this context: `X` may be the
    /// short or the qualified name, with or without `global::`.
    pub fn belongs_to(&self, context: &DbContextType) -> bool {
        match &self.context {
            None => false,
            Some(raw) => {
                let raw = raw.trim().trim_start_matches("global::");
                raw == context.full_name || (!raw.contains('.') && raw == context.name)
            }
        }
    }
}

/// `20240115093000_AddTransformers` → `AddTransformers`; an id without the
/// timestamp prefix is its own name.
pub fn migration_name(id: &str) -> &str {
    match id.split_once('_') {
        Some((stamp, name)) if !stamp.is_empty() && stamp.bytes().all(|b| b.is_ascii_digit()) => {
            name
        }
        _ => id,
    }
}

/// What discovery found in the IDE project.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Solution {
    pub projects: Vec<DotnetProject>,
    pub contexts: Vec<DbContextType>,
    /// Oldest first.
    pub migrations: Vec<Migration>,
}

impl Solution {
    pub fn project(&self, path: &str) -> Option<&DotnetProject> {
        let path = paths::normalize(path);
        self.projects.iter().find(|p| p.path == path)
    }

    /// The project whose directory holds `file` (the deepest one).
    pub fn project_of(&self, file: &str) -> Option<&DotnetProject> {
        let file = paths::normalize(file);
        self.projects
            .iter()
            .filter(|p| paths::is_within(&file, p.directory()))
            .max_by_key(|p| p.directory().len())
    }

    /// The project a selected path points at: its `.csproj`, its folder, or a file in it.
    pub fn project_at(&self, path: &str) -> Option<&DotnetProject> {
        let path = paths::normalize(path);
        self.project(&path)
            .or_else(|| self.projects.iter().find(|p| p.directory() == path))
            .or_else(|| self.project_of(&path))
    }

    /// `project` and everything it references, directly or not.
    pub fn closure(&self, project: &str) -> Vec<&DotnetProject> {
        let mut seen: Vec<&DotnetProject> = Vec::new();
        let mut stack = vec![paths::normalize(project)];
        while let Some(path) = stack.pop() {
            let Some(p) = self.project(&path) else {
                continue;
            };
            if seen.iter().any(|s| s.path == p.path) {
                continue;
            }
            seen.push(p);
            stack.extend(p.references.iter().cloned());
        }
        seen
    }

    /// Whether `from` references `to`, directly or not (or is it).
    pub fn depends_on(&self, from: &str, to: &str) -> bool {
        let to = paths::normalize(to);
        self.closure(from).iter().any(|p| p.path == to)
    }

    /// The contexts a migrations project can use: its own and those of the
    /// projects it references. When none are there (a context EF finds
    /// through a package, say), every context, so the user can still pick.
    pub fn contexts_for(&self, migrations_project: &str) -> Vec<&DbContextType> {
        let closure = self.closure(migrations_project);
        let own: Vec<_> = self
            .contexts
            .iter()
            .filter(|c| closure.iter().any(|p| p.path == c.project))
            .collect();
        if own.is_empty() {
            self.contexts.iter().collect()
        } else {
            own
        }
    }

    pub fn context(&self, full_name: &str) -> Option<&DbContextType> {
        self.contexts
            .iter()
            .find(|c| c.full_name == full_name)
            .or_else(|| {
                // A bare name is fine when it is unambiguous.
                let mut named = self.contexts.iter().filter(|c| c.name == full_name);
                match (named.next(), named.next()) {
                    (Some(c), None) => Some(c),
                    _ => None,
                }
            })
    }

    /// The migrations of `context` in `migrations_project`, oldest first. With
    /// a single context in the solution, migrations without the attribute count too.
    pub fn migrations_of(&self, migrations_project: &str, context: &str) -> Vec<&Migration> {
        let project = paths::normalize(migrations_project);
        let context = self.context(context);
        let single = self.contexts.len() <= 1;
        self.migrations
            .iter()
            .filter(|m| m.project == project)
            .filter(|m| match context {
                Some(c) => m.belongs_to(c) || (single && m.context.is_none()),
                None => true,
            })
            .collect()
    }
}

/// The actions of Rider's Tools › Entity Framework Core menu, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Operation {
    AddMigration,
    RemoveMigration,
    GenerateScript,
    UpdateDatabase,
    DropDatabase,
    ScaffoldDbContext,
}

impl Operation {
    pub const ALL: [Operation; 6] = [
        Self::AddMigration,
        Self::RemoveMigration,
        Self::GenerateScript,
        Self::UpdateDatabase,
        Self::DropDatabase,
        Self::ScaffoldDbContext,
    ];

    /// The command that opens its dialog.
    pub fn command(self) -> &'static str {
        match self {
            Self::AddMigration => "add-migration",
            Self::RemoveMigration => "remove-migration",
            Self::GenerateScript => "generate-script",
            Self::UpdateDatabase => "update-database",
            Self::DropDatabase => "drop-database",
            Self::ScaffoldDbContext => "scaffold-dbcontext",
        }
    }

    /// The `[[contributes.dialogs]]` id.
    pub fn dialog(self) -> &'static str {
        match self {
            Self::AddMigration => "add-migration-dialog",
            Self::RemoveMigration => "remove-migration-dialog",
            Self::GenerateScript => "generate-script-dialog",
            Self::UpdateDatabase => "update-database-dialog",
            Self::DropDatabase => "drop-database-dialog",
            Self::ScaffoldDbContext => "scaffold-dbcontext-dialog",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::AddMigration => "Add Migration",
            Self::RemoveMigration => "Remove Last Migration",
            Self::GenerateScript => "Generate SQL Script",
            Self::UpdateDatabase => "Update Database",
            Self::DropDatabase => "Drop Database",
            Self::ScaffoldDbContext => "Scaffold DbContext",
        }
    }

    /// The EF Core CLI reference for the command it runs (the dialog's `?` button).
    pub fn help_url(self) -> &'static str {
        match self {
            Self::AddMigration => "https://learn.microsoft.com/ef/core/cli/dotnet#dotnet-ef-migrations-add",
            Self::RemoveMigration => {
                "https://learn.microsoft.com/ef/core/cli/dotnet#dotnet-ef-migrations-remove"
            }
            Self::GenerateScript => {
                "https://learn.microsoft.com/ef/core/cli/dotnet#dotnet-ef-migrations-script"
            }
            Self::UpdateDatabase => {
                "https://learn.microsoft.com/ef/core/cli/dotnet#dotnet-ef-database-update"
            }
            Self::DropDatabase => "https://learn.microsoft.com/ef/core/cli/dotnet#dotnet-ef-database-drop",
            Self::ScaffoldDbContext => {
                "https://learn.microsoft.com/ef/core/cli/dotnet#dotnet-ef-dbcontext-scaffold"
            }
        }
    }

    /// Whether it works on an existing DbContext (all but Scaffold, which makes one).
    pub fn uses_context(self) -> bool {
        self != Self::ScaffoldDbContext
    }

    pub fn from_command(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|o| o.command() == id)
    }

    pub fn from_dialog(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|o| o.dialog() == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(path: &str, references: &[&str]) -> DotnetProject {
        DotnetProject {
            path: path.into(),
            name: paths::stem(path).into(),
            relative_path: path.trim_start_matches("/repo/").into(),
            kind: ProjectKind::Library,
            target_frameworks: vec![],
            ef: EfPackages::default(),
            references: references.iter().map(|r| (*r).to_owned()).collect(),
            connection_names: vec![],
        }
    }

    fn context(name: &str, ns: &str, project: &str) -> DbContextType {
        DbContextType {
            name: name.into(),
            full_name: format!("{ns}.{name}"),
            project: project.into(),
            file: format!("{}/{name}.cs", paths::parent(project)),
        }
    }

    fn solution() -> Solution {
        let api = "/repo/src/Api/Api.csproj";
        let data = "/repo/src/Data/Data.csproj";
        let core = "/repo/src/Core/Core.csproj";
        Solution {
            projects: vec![
                project(api, &[data]),
                project(data, &[core]),
                project(core, &[]),
            ],
            contexts: vec![
                context("AppDb", "Data", data),
                context("AuditDb", "Core", core),
            ],
            migrations: vec![
                Migration::from_id(
                    "20240101000000_Init",
                    Some("Data.AppDb".into()),
                    data.into(),
                    "x".into(),
                ),
                Migration::from_id(
                    "20240102000000_Audit",
                    Some("AuditDb".into()),
                    data.into(),
                    "y".into(),
                ),
                Migration::from_id(
                    "20240103000000_Seed",
                    Some("global::Data.AppDb".into()),
                    data.into(),
                    "z".into(),
                ),
            ],
        }
    }

    #[test]
    fn migration_names_drop_the_timestamp_only() {
        assert_eq!(
            migration_name("20240115093000_AddTransformers"),
            "AddTransformers"
        );
        assert_eq!(
            migration_name("20240115093000_Add_Transformers"),
            "Add_Transformers"
        );
        assert_eq!(migration_name("Initial_Create"), "Initial_Create");
        assert_eq!(migration_name("Initial"), "Initial");
    }

    #[test]
    fn contexts_come_from_the_project_and_its_references() {
        let s = solution();
        let names = |p: &str| {
            s.contexts_for(p)
                .iter()
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names("/repo/src/Data/Data.csproj"), ["AppDb", "AuditDb"]);
        assert_eq!(names("/repo/src/Core/Core.csproj"), ["AuditDb"]);
        assert!(s.depends_on("/repo/src/Api/Api.csproj", "/repo/src/Core/Core.csproj"));
        assert!(!s.depends_on("/repo/src/Core/Core.csproj", "/repo/src/Api/Api.csproj"));
    }

    #[test]
    fn migrations_are_matched_to_their_context_by_short_or_full_name() {
        let s = solution();
        let ids = |c: &str| {
            s.migrations_of("/repo/src/Data/Data.csproj", c)
                .iter()
                .map(|m| m.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("Data.AppDb"), ["Init", "Seed"]);
        assert_eq!(ids("AppDb"), ["Init", "Seed"]);
        assert_eq!(ids("Core.AuditDb"), ["Audit"]);
    }

    #[test]
    fn reference_cycles_do_not_loop() {
        let mut s = solution();
        s.projects[2]
            .references
            .push("/repo/src/Data/Data.csproj".into());
        assert_eq!(s.closure("/repo/src/Core/Core.csproj").len(), 2);
    }

    #[test]
    fn files_belong_to_the_deepest_project_directory() {
        let mut s = solution();
        s.projects
            .push(project("/repo/src/Data/Nested/Nested.csproj", &[]));
        assert_eq!(
            s.project_of("/repo/src/Data/Nested/X.cs").unwrap().name,
            "Nested"
        );
        assert_eq!(
            s.project_of("/repo/src/Data/Migrations/X.cs").unwrap().name,
            "Data"
        );
        assert!(s.project_of("/repo/src/DataX/X.cs").is_none());
    }
}
