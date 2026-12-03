Entity Framework Core without leaving the IDE, in the same dialogs Rider has under **Tools › Entity Framework Core**:

- **Add Migration…** — type a name, pick the migrations project, startup project and DbContext; the new migration opens in the editor.
- **Remove Last Migration…** — shows which migration will go; optionally reverts it in the database first (`--force`).
- **Generate SQL Script…** — from one migration to another (or the whole history), to a file or an editor tab; idempotent and without transactions if you like.
- **Update Database…** — migrate to the latest migration, to any earlier one, or revert everything (`0`), with the startup project's default connection or another one.
- **Drop Database…** — drops the database the DbContext connects to, after one more confirmation; a dry run shows which database that is.
- **Scaffold DbContext…** — reverse-engineers a DbContext and entity types from an existing database: connection, provider, folders, namespaces, schemas, tables and the usual switches.

The dialogs are filled from your sources, without building anything: projects from the `.csproj` files, `DbContext` classes (including ones that derive from your own base context), migrations from their `[Migration]` and `[DbContext]` attributes, providers from package references, and connection names from `appsettings*.json` (offered as `Name=ConnectionStrings:<name>`; values are never read out). Like Rider, the defaults are the project you right-clicked, else your last choices, else the project that already has migrations and an executable that references it.

Each dialog has Rider's groups: **Common**, **Additional Options**, **Build Options** (`--no-build`, configuration, target framework) and **Execution** (`--verbose`, extra arguments such as `-- --environment Development`, and the EF Core tools version). **Preview** shows the exact command; **?** opens the EF Core CLI reference.

On **OK** the plugin runs `dotnet ef …` as a background task you can cancel. Its output goes to the **Entity Framework Core** tab of the Output tool window, and a notification says how it went.

### Requirements

- The .NET SDK, and the EF Core tools: `dotnet tool install --global dotnet-ef` (or a local tool manifest in the solution).
- The startup project references `Microsoft.EntityFrameworkCore.Design`.

### Where to find it

- **Tools** menu, and **Find Action** (category *Entity Framework Core*).
- Right-click a project in the **Project** view › **Entity Framework Core**.

### Permissions

| Capability | Why |
| --- | --- |
| `project.read` | Reads `.csproj` files and the names in `ConnectionStrings`, and searches C# sources to fill the dialogs; opens the files EF Core generates. |
| `process:dotnet` | Runs `dotnet ef` (migrations add / remove / script, database update / drop, dbcontext scaffold, `--version`) in the project folder. Nothing else is run. |
| `storage` | Remembers your last projects, DbContext, folders and build options. Connection strings are never stored. |

### Settings

**Settings › Plugins › Entity Framework Core**: open the new migration after adding it (on by default).
