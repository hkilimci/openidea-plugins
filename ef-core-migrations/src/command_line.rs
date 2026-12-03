//! What the dialogs edit ([`EfOptions`]) and the `dotnet ef` command line it
//! becomes ([`EfCommand`]). Validation lives here so the dialog's preview and
//! the actual run can never disagree.

use serde::{Deserialize, Serialize};

use crate::model::{Operation, Solution};
use crate::paths;

/// The fields of the dialogs. Unused fields are ignored by an operation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EfOptions {
    /// Absolute `.csproj` path (`--project`): the migrations project, or the
    /// project Scaffold DbContext writes into.
    pub migrations_project: String,
    /// Absolute `.csproj` path (`--startup-project`).
    pub startup_project: String,
    /// Full name of the DbContext (`--context`); empty lets EF pick the only one.
    pub context: String,
    /// `--configuration`; empty is the SDK default (Debug).
    pub build_configuration: String,
    /// `--framework`; needed when the startup project targets several.
    pub target_framework: String,
    /// `--no-build`
    pub no_build: bool,
    /// `--verbose` (Execution › Enable diagnostic logging).
    pub verbose: bool,
    /// Extra arguments, shell-quoted; `-- …` passes arguments to the app.
    pub additional_arguments: String,

    /// Add Migration: the name.
    pub migration_name: String,
    /// Add Migration: `--output-dir`, relative to the migrations project; empty is EF's default.
    pub output_dir: String,
    /// Add Migration: `--namespace`; empty derives it from the folder.
    pub namespace: String,

    /// `--force`. Remove Last Migration: revert it in the database if applied.
    /// Scaffold DbContext: overwrite existing files.
    pub force: bool,

    /// Generate SQL Script: the migration to start after; empty or `0` is the empty database.
    pub from_migration: String,
    /// Generate SQL Script: the last migration to include; empty is the latest.
    pub to_migration: String,
    /// Generate SQL Script: `--output`, relative to the project root (EF's
    /// working directory); empty shows the script in an editor tab.
    pub output_file: String,
    /// Generate SQL Script: `--idempotent`.
    pub idempotent: bool,
    /// Generate SQL Script: `--no-transactions`.
    pub no_transactions: bool,

    /// Update Database: empty for the latest migration, `0` to revert all.
    pub target_migration: String,
    /// Update Database: pass [`connection`](Self::connection) instead of using
    /// the startup project's default connection.
    pub custom_connection: bool,
    /// Update Database and Scaffold DbContext: a connection string or
    /// `Name=ConnectionStrings:<key>`. Never stored; masked unless it is a `Name=` reference.
    pub connection: String,

    /// Drop Database: `--dry-run`.
    pub dry_run: bool,

    /// Scaffold DbContext: the provider package (`Npgsql.EntityFrameworkCore.PostgreSQL`).
    pub provider: String,
    /// Scaffold DbContext: `--context`, the name of the class to generate.
    pub context_name: String,
    /// Scaffold DbContext: `--context-dir`, relative to the project.
    pub context_dir: String,
    /// Scaffold DbContext: `--context-namespace`.
    pub context_namespace: String,
    /// Scaffold DbContext: `--output-dir` of the entity types, relative to the project.
    pub entities_dir: String,
    /// Scaffold DbContext: `--namespace` of the entity types.
    pub entities_namespace: String,
    /// Scaffold DbContext: `--schema` each, separated by commas or lines.
    pub schemas: String,
    /// Scaffold DbContext: `--table` each, separated by commas or lines.
    pub tables: String,
    /// Scaffold DbContext: `--data-annotations`.
    pub data_annotations: bool,
    /// Scaffold DbContext: `--use-database-names`.
    pub use_database_names: bool,
    /// Scaffold DbContext: `--no-onconfiguring`.
    pub no_onconfiguring: bool,
    /// Scaffold DbContext: `--no-pluralize`.
    pub no_pluralize: bool,
}

impl EfOptions {
    /// The choices worth remembering for next time: projects, context, folders
    /// and switches — not names, targets, table lists or connection strings.
    pub fn remembered(&self) -> EfOptions {
        EfOptions {
            migrations_project: self.migrations_project.clone(),
            startup_project: self.startup_project.clone(),
            context: self.context.clone(),
            build_configuration: self.build_configuration.clone(),
            target_framework: self.target_framework.clone(),
            no_build: self.no_build,
            verbose: self.verbose,
            additional_arguments: self.additional_arguments.clone(),
            output_dir: self.output_dir.clone(),
            output_file: self.output_file.clone(),
            idempotent: self.idempotent,
            no_transactions: self.no_transactions,
            provider: self.provider.clone(),
            context_dir: self.context_dir.clone(),
            context_namespace: self.context_namespace.clone(),
            entities_dir: self.entities_dir.clone(),
            entities_namespace: self.entities_namespace.clone(),
            data_annotations: self.data_annotations,
            use_database_names: self.use_database_names,
            no_onconfiguring: self.no_onconfiguring,
            no_pluralize: self.no_pluralize,
            ..EfOptions::default()
        }
    }
}

/// `Name=ConnectionStrings:Default`: a reference EF resolves from the startup
/// project's configuration, safe to show.
pub fn is_named_connection(connection: &str) -> bool {
    connection
        .trim_start()
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("name="))
}

/// `dbo, sales` or one per line → `["dbo", "sales"]`.
pub fn split_names(text: &str) -> Vec<String> {
    text.split([',', ';', '\n', '\r'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `dotnet` plus these arguments, run in the IDE project's root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EfCommand {
    pub args: Vec<String>,
    /// Index of an argument to hide when shown (the connection string).
    secret: Option<usize>,
}

impl EfCommand {
    /// The command as the user would type it, with the connection string masked.
    pub fn display(&self) -> String {
        let mut out = String::from("dotnet");
        for (i, arg) in self.args.iter().enumerate() {
            out.push(' ');
            if Some(i) == self.secret {
                out.push_str("\"***\"");
            } else {
                out.push_str(&quote(arg));
            }
        }
        out
    }
}

/// Builds the command, or says what is missing or wrong.
pub fn build(
    operation: Operation,
    options: &EfOptions,
    solution: &Solution,
    root: &str,
) -> Result<EfCommand, Vec<String>> {
    let mut errors = Vec::new();
    let mut secret = None;

    let migrations = options.migrations_project.trim();
    let startup = options.startup_project.trim();
    if migrations.is_empty() {
        errors.push(if operation == Operation::ScaffoldDbContext {
            "Choose the project to scaffold into.".to_owned()
        } else {
            "Choose the migrations project.".to_owned()
        });
    } else if solution.project(migrations).is_none() {
        errors.push(format!(
            "{} is not a project of this solution.",
            paths::stem(migrations)
        ));
    }
    if startup.is_empty() {
        errors.push("Choose the startup project.".to_owned());
    } else if solution.project(startup).is_none() {
        errors.push(format!(
            "{} is not a project of this solution.",
            paths::stem(startup)
        ));
    }
    let extra = match split_arguments(&options.additional_arguments) {
        Ok(a) => a,
        Err(e) => {
            errors.push(e);
            Vec::new()
        }
    };

    let mut args: Vec<String> = vec!["ef".into()];
    match operation {
        Operation::AddMigration => {
            let name = options.migration_name.trim();
            if name.is_empty() {
                errors.push("Enter a name for the migration.".to_owned());
            } else if !is_identifier(name) {
                errors.push(format!("'{name}' is not a valid C# identifier."));
            } else if solution
                .migrations_of(migrations, &options.context)
                .iter()
                .any(|m| m.name.eq_ignore_ascii_case(name))
            {
                errors.push(format!("A migration named '{name}' already exists."));
            }
            args.extend(["migrations".into(), "add".into(), name.to_owned()]);
        }
        Operation::RemoveMigration => args.extend(["migrations".into(), "remove".into()]),
        Operation::GenerateScript => {
            args.extend(["migrations".into(), "script".into()]);
            // EF's FROM defaults to 0 and TO to the latest; TO needs FROM before it.
            let from = options.from_migration.trim();
            let to = options.to_migration.trim();
            if !to.is_empty() {
                args.push(if from.is_empty() { "0" } else { from }.to_owned());
                args.push(to.to_owned());
            } else if !from.is_empty() && from != "0" {
                args.push(from.to_owned());
            }
            if from == to && !from.is_empty() {
                errors.push("The script would be empty: choose two different migrations.".to_owned());
            }
        }
        Operation::UpdateDatabase => {
            args.extend(["database".into(), "update".into()]);
            let target = options.target_migration.trim();
            if !target.is_empty() {
                args.push(target.to_owned());
            }
            if options.custom_connection && options.connection.trim().is_empty() {
                errors.push(
                    "Enter a connection, or use the default connection of the startup project."
                        .to_owned(),
                );
            }
        }
        Operation::DropDatabase => args.extend(["database".into(), "drop".into()]),
        Operation::ScaffoldDbContext => {
            args.extend(["dbcontext".into(), "scaffold".into()]);
            let connection = options.connection.trim();
            let provider = options.provider.trim();
            if connection.is_empty() {
                errors.push(
                    "Enter the connection string, or Name=ConnectionStrings:<name>.".to_owned(),
                );
            }
            if provider.is_empty() {
                errors.push("Choose the database provider.".to_owned());
            }
            let name = options.context_name.trim();
            if !name.is_empty() && !is_identifier(name) {
                errors.push(format!("DbContext name: '{name}' is not a valid C# identifier."));
            }
            if !is_named_connection(connection) {
                secret = Some(args.len());
            }
            args.extend([connection.to_owned(), provider.to_owned()]);
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    let root = paths::normalize(root);
    let arg_path = |p: &str| paths::relative_to(&paths::normalize(p), &root).to_owned();
    args.extend([
        "--project".into(),
        arg_path(migrations),
        "--startup-project".into(),
        arg_path(startup),
    ]);
    if operation.uses_context() && !options.context.trim().is_empty() {
        args.extend(["--context".into(), options.context.trim().to_owned()]);
    }
    if !options.build_configuration.trim().is_empty() {
        args.extend([
            "--configuration".into(),
            options.build_configuration.trim().to_owned(),
        ]);
    }
    if !options.target_framework.trim().is_empty() {
        args.extend([
            "--framework".into(),
            options.target_framework.trim().to_owned(),
        ]);
    }
    if options.no_build {
        args.push("--no-build".into());
    }
    match operation {
        Operation::AddMigration => {
            if !options.output_dir.trim().is_empty() {
                args.extend(["--output-dir".into(), options.output_dir.trim().to_owned()]);
            }
            if !options.namespace.trim().is_empty() {
                args.extend(["--namespace".into(), options.namespace.trim().to_owned()]);
            }
            // The paths of the new files come back as data lines.
            args.push("--json".into());
        }
        Operation::RemoveMigration => {
            if options.force {
                args.push("--force".into());
            }
        }
        Operation::GenerateScript => {
            let output = options.output_file.trim();
            if !output.is_empty() {
                args.extend(["--output".into(), output.to_owned()]);
            }
            if options.idempotent {
                args.push("--idempotent".into());
            }
            if options.no_transactions {
                args.push("--no-transactions".into());
            }
        }
        Operation::UpdateDatabase => {
            let connection = options.connection.trim();
            if options.custom_connection && !connection.is_empty() {
                args.push("--connection".into());
                if !is_named_connection(connection) {
                    secret = Some(args.len());
                }
                args.push(connection.to_owned());
            }
        }
        Operation::DropDatabase => {
            // EF would ask y/N on a console nobody sees; the dialog and the
            // confirmation before the run stand in for it.
            args.push("--force".into());
            if options.dry_run {
                args.push("--dry-run".into());
            }
        }
        Operation::ScaffoldDbContext => {
            let mut value = |flag: &str, text: &str| {
                if !text.trim().is_empty() {
                    args.extend([flag.to_owned(), text.trim().to_owned()]);
                }
            };
            value("--output-dir", &options.entities_dir);
            value("--namespace", &options.entities_namespace);
            value("--context", &options.context_name);
            value("--context-dir", &options.context_dir);
            value("--context-namespace", &options.context_namespace);
            for schema in split_names(&options.schemas) {
                args.extend(["--schema".into(), schema]);
            }
            for table in split_names(&options.tables) {
                args.extend(["--table".into(), table]);
            }
            for (on, flag) in [
                (options.data_annotations, "--data-annotations"),
                (options.use_database_names, "--use-database-names"),
                (options.no_onconfiguring, "--no-onconfiguring"),
                (options.no_pluralize, "--no-pluralize"),
                (options.force, "--force"),
            ] {
                if on {
                    args.push(flag.into());
                }
            }
            // The paths of the new files come back as data lines.
            args.push("--json".into());
        }
    }
    if options.verbose {
        args.push("--verbose".into());
    }
    // Level prefixes let the output be split into messages, warnings, errors and data.
    args.extend(["--no-color".into(), "--prefix-output".into()]);
    args.extend(extra);
    Ok(EfCommand { args, secret })
}

/// A C# identifier as EF accepts it for a migration name (ASCII letters,
/// digits and `_`, not starting with a digit).
pub fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Splits like a shell: whitespace separates, `"…"` and `'…'` group, `\"` is a
/// quote inside double quotes.
pub fn split_arguments(text: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut quote: Option<char> = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) if c == q => quote = None,
            Some('"') if c == '\\' && chars.peek() == Some(&'"') => {
                current.push(chars.next().unwrap())
            }
            Some(_) => current.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                started = true;
            }
            None if c.is_whitespace() => {
                if started {
                    out.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            None => {
                current.push(c);
                started = true;
            }
        }
    }
    if quote.is_some() {
        return Err("Additional arguments: a quote is not closed.".to_owned());
    }
    if started {
        out.push(current);
    }
    Ok(out)
}

fn quote(arg: &str) -> String {
    if !arg.is_empty()
        && !arg
            .chars()
            .any(|c| c.is_whitespace() || c == '"' || c == '\'')
    {
        return arg.to_owned();
    }
    format!("\"{}\"", arg.replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DbContextType, DotnetProject, EfPackages, Migration, ProjectKind};

    const DATA: &str = "/repo/src/Mbs.Data/Mbs.Data.csproj";
    const API: &str = "/repo/src/Mbs.Api/Mbs.Api.csproj";

    fn solution() -> Solution {
        let p = |path: &str, kind| DotnetProject {
            path: path.into(),
            name: paths::stem(path).into(),
            relative_path: paths::relative_to(path, "/repo").into(),
            kind,
            target_frameworks: vec!["net8.0".into()],
            ef: EfPackages::default(),
            references: vec![],
            connection_names: vec![],
        };
        Solution {
            projects: vec![
                p(API, ProjectKind::Executable),
                p(DATA, ProjectKind::Library),
            ],
            contexts: vec![DbContextType {
                name: "MbsDbContext".into(),
                full_name: "Mbs.Data.MbsDbContext".into(),
                project: DATA.into(),
                file: "/repo/src/Mbs.Data/MbsDbContext.cs".into(),
            }],
            migrations: vec![Migration::from_id(
                "20240101000000_Initial",
                Some("MbsDbContext".into()),
                DATA.into(),
                "/repo/src/Mbs.Data/Migrations/20240101000000_Initial.Designer.cs".into(),
            )],
        }
    }

    fn options() -> EfOptions {
        EfOptions {
            migrations_project: DATA.into(),
            startup_project: API.into(),
            context: "Mbs.Data.MbsDbContext".into(),
            ..EfOptions::default()
        }
    }

    #[test]
    fn add_migration_uses_relative_project_paths_and_json() {
        let o = EfOptions {
            migration_name: "AddTransformers".into(),
            output_dir: "Data/Migrations".into(),
            ..options()
        };
        let cmd = build(Operation::AddMigration, &o, &solution(), "/repo").unwrap();
        assert_eq!(
            cmd.display(),
            "dotnet ef migrations add AddTransformers --project src/Mbs.Data/Mbs.Data.csproj \
             --startup-project src/Mbs.Api/Mbs.Api.csproj --context Mbs.Data.MbsDbContext \
             --output-dir Data/Migrations --json --no-color --prefix-output"
        );
    }

    #[test]
    fn add_migration_rejects_bad_and_existing_names() {
        let s = solution();
        let err = |name: &str| {
            build(
                Operation::AddMigration,
                &EfOptions {
                    migration_name: name.into(),
                    ..options()
                },
                &s,
                "/repo",
            )
            .unwrap_err()
        };
        assert_eq!(err(""), ["Enter a name for the migration."]);
        assert_eq!(err("2Fast"), ["'2Fast' is not a valid C# identifier."]);
        assert_eq!(
            err("add transformers"),
            ["'add transformers' is not a valid C# identifier."]
        );
        assert_eq!(
            err("initial"),
            ["A migration named 'initial' already exists."]
        );
    }

    #[test]
    fn update_database_targets_and_masks_the_connection() {
        let o = EfOptions {
            target_migration: "0".into(),
            connection: "Host=db;Password=secret".into(),
            custom_connection: true,
            verbose: true,
            build_configuration: "Release".into(),
            target_framework: "net8.0".into(),
            no_build: true,
            additional_arguments: r#"-- --environment "Local Dev""#.into(),
            ..options()
        };
        let cmd = build(Operation::UpdateDatabase, &o, &solution(), "/repo").unwrap();
        assert!(cmd.args.contains(&"Host=db;Password=secret".to_owned()));
        assert_eq!(
            cmd.display(),
            "dotnet ef database update 0 --project src/Mbs.Data/Mbs.Data.csproj \
             --startup-project src/Mbs.Api/Mbs.Api.csproj --context Mbs.Data.MbsDbContext \
             --configuration Release --framework net8.0 --no-build --connection \"***\" \
             --verbose --no-color --prefix-output -- --environment \"Local Dev\""
        );
    }

    #[test]
    fn remove_migration_with_force() {
        let o = EfOptions {
            force: true,
            context: String::new(),
            ..options()
        };
        let cmd = build(Operation::RemoveMigration, &o, &solution(), "/repo/").unwrap();
        assert_eq!(
            cmd.args,
            [
                "ef",
                "migrations",
                "remove",
                "--project",
                "src/Mbs.Data/Mbs.Data.csproj",
                "--startup-project",
                "src/Mbs.Api/Mbs.Api.csproj",
                "--force",
                "--no-color",
                "--prefix-output"
            ]
        );
    }

    #[test]
    fn projects_must_be_chosen_from_the_solution() {
        let o = EfOptions {
            migrations_project: String::new(),
            startup_project: "/elsewhere/X.csproj".into(),
            ..options()
        };
        assert_eq!(
            build(Operation::RemoveMigration, &o, &solution(), "/repo").unwrap_err(),
            [
                "Choose the migrations project.",
                "X is not a project of this solution."
            ]
        );
    }

    #[test]
    fn splits_arguments_like_a_shell() {
        assert_eq!(
            split_arguments(r#"  -- --env "Local Dev" 'a b' x\y "" "#).unwrap(),
            ["--", "--env", "Local Dev", "a b", r"x\y", ""]
        );
        assert_eq!(split_arguments(r#""say \"hi\"""#).unwrap(), [r#"say "hi""#]);
        assert!(split_arguments("\"open").is_err());
        assert!(split_arguments("").unwrap().is_empty());
    }

    #[test]
    fn remembers_choices_but_not_secrets_or_names() {
        let o = EfOptions {
            migration_name: "X".into(),
            connection: "pw".into(),
            target_migration: "0".into(),
            force: true,
            ..options()
        };
        let r = o.remembered();
        assert_eq!(r.migrations_project, DATA);
        assert!(
            r.connection.is_empty()
                && r.migration_name.is_empty()
                && r.target_migration.is_empty()
                && !r.force
        );
    }

    #[test]
    fn generate_script_passes_from_before_to() {
        let script = |from: &str, to: &str| {
            let o = EfOptions {
                from_migration: from.into(),
                to_migration: to.into(),
                output_file: "src/Mbs.Data/update.sql".into(),
                idempotent: true,
                no_transactions: true,
                ..options()
            };
            build(Operation::GenerateScript, &o, &solution(), "/repo").map(|c| c.display())
        };
        assert_eq!(
            script("", "20240101000000_Initial").unwrap(),
            "dotnet ef migrations script 0 20240101000000_Initial --project src/Mbs.Data/Mbs.Data.csproj \
             --startup-project src/Mbs.Api/Mbs.Api.csproj --context Mbs.Data.MbsDbContext \
             --output src/Mbs.Data/update.sql --idempotent --no-transactions --no-color --prefix-output"
        );
        assert!(script("0", "").unwrap().starts_with("dotnet ef migrations script --project"));
        assert!(
            script("20240101000000_Initial", "")
                .unwrap()
                .starts_with("dotnet ef migrations script 20240101000000_Initial --project")
        );
        assert!(script("20240101000000_Initial", "20240101000000_Initial").is_err());
    }

    #[test]
    fn update_database_uses_the_default_connection_unless_told_otherwise() {
        let o = EfOptions {
            connection: "Host=db".into(),
            ..options()
        };
        let cmd = build(Operation::UpdateDatabase, &o, &solution(), "/repo").unwrap();
        assert!(!cmd.args.contains(&"--connection".to_owned()), "unchecked: ignored");

        let custom = EfOptions {
            custom_connection: true,
            connection: String::new(),
            ..options()
        };
        assert_eq!(
            build(Operation::UpdateDatabase, &custom, &solution(), "/repo").unwrap_err(),
            ["Enter a connection, or use the default connection of the startup project."]
        );

        let named = EfOptions {
            custom_connection: true,
            connection: "Name=ConnectionStrings:Default".into(),
            ..options()
        };
        let cmd = build(Operation::UpdateDatabase, &named, &solution(), "/repo").unwrap();
        assert!(
            cmd.display().contains("--connection Name=ConnectionStrings:Default"),
            "a Name= reference is not a secret"
        );
    }

    #[test]
    fn drop_database_never_waits_for_a_console_answer() {
        let o = EfOptions {
            dry_run: true,
            ..options()
        };
        let cmd = build(Operation::DropDatabase, &o, &solution(), "/repo").unwrap();
        assert_eq!(
            cmd.display(),
            "dotnet ef database drop --project src/Mbs.Data/Mbs.Data.csproj \
             --startup-project src/Mbs.Api/Mbs.Api.csproj --context Mbs.Data.MbsDbContext \
             --force --dry-run --no-color --prefix-output"
        );
    }

    #[test]
    fn scaffold_masks_the_connection_and_lists_schemas_and_tables() {
        let o = EfOptions {
            connection: "Host=db;Password=secret".into(),
            provider: "Npgsql.EntityFrameworkCore.PostgreSQL".into(),
            context_name: "LegacyDb".into(),
            context_dir: "Data".into(),
            entities_dir: "Entities".into(),
            schemas: "public, billing".into(),
            tables: "meters\npublic.tariffs".into(),
            data_annotations: true,
            no_onconfiguring: true,
            force: true,
            ..options()
        };
        let cmd = build(Operation::ScaffoldDbContext, &o, &solution(), "/repo").unwrap();
        assert_eq!(cmd.args[3], "Host=db;Password=secret");
        assert_eq!(
            cmd.display(),
            "dotnet ef dbcontext scaffold \"***\" Npgsql.EntityFrameworkCore.PostgreSQL \
             --project src/Mbs.Data/Mbs.Data.csproj --startup-project src/Mbs.Api/Mbs.Api.csproj \
             --output-dir Entities --context LegacyDb --context-dir Data --schema public --schema billing \
             --table meters --table public.tariffs --data-annotations --no-onconfiguring --force --json \
             --no-color --prefix-output"
        );
        let named = EfOptions {
            connection: "name=Legacy".into(),
            ..o.clone()
        };
        assert!(
            build(Operation::ScaffoldDbContext, &named, &solution(), "/repo")
                .unwrap()
                .display()
                .starts_with("dotnet ef dbcontext scaffold name=Legacy Npgsql")
        );
        let empty = EfOptions {
            context_name: "2Legacy".into(),
            ..options()
        };
        assert_eq!(
            build(Operation::ScaffoldDbContext, &empty, &solution(), "/repo").unwrap_err(),
            [
                "Enter the connection string, or Name=ConnectionStrings:<name>.",
                "Choose the database provider.",
                "DbContext name: '2Legacy' is not a valid C# identifier."
            ]
        );
    }
}
