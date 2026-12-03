# Entity Framework Core Migrations for OpenIDEA

Rider's **Tools › Entity Framework Core** actions for [OpenIDEA](https://openidea.sh): **Add Migration…**, **Remove Last Migration…**, **Generate SQL Script…**, **Update Database…**, **Drop Database…** and **Scaffold DbContext…**, each with a dialog that is pre-filled from your solution and runs `dotnet ef` in the background.

What users see is described in [OVERVIEW.md](OVERVIEW.md) (it is the plugin's Overview page in Settings › Plugins and on the marketplace).

## Why it needs each permission

| Capability | Risk | Why |
| --- | --- | --- |
| `process:dotnet` | High | The plugin's only job is to run the EF Core CLI: `dotnet ef migrations add/remove/script`, `dotnet ef database update/drop`, `dotnet ef dbcontext scaffold`, with the arguments shown in the dialog's preview, and `dotnet ef --version` for the *EF Core tools* line. It runs nothing else. `database drop` runs only after a confirmation. OpenIDEA pins the `dotnet` executable by path and hash, so after a .NET SDK update it asks you to approve it again. |
| `project.read` | Low | Lists `.csproj` files, reads the keys (not the values) of `ConnectionStrings` in each project's `appsettings*.json`, searches `*.cs` files for `DbContext` classes and `[Migration]` attributes, and opens the files EF Core generates. |
| `storage` | Low | Remembers the last projects, DbContext, folders and switches per project (Scaffold DbContext separately). Migration names, targets, table lists and connection strings are never stored. |

## How it works

```
command ─► discovery (find .csproj, Find in Files) ─► dialog page (web/dialog.html)
                                                         │  ready / preview / submit / help / browse
                                                         ▼
                       Output tab ◄── runner (dotnet ef …, cancellable task) ◄── command_line
```

| Module | Role |
| --- | --- |
| `src/model.rs` | The domain: `DotnetProject`, `DbContextType`, `Migration`, `Solution`, `Operation` (the six actions, in Rider's menu order). |
| `src/discovery.rs` | Parses `.csproj` files (kind, frameworks, references, EF packages and providers), `ConnectionStrings` keys of `appsettings*.json`, and C# declaration lines; finds contexts transitively (`class MbsDbContext : MbsContextBase`, where the base derives from `DbContext`). No build needed. |
| `src/dialog.rs` | The page protocol and the Rider-style defaults (right-clicked project › last choices › project with migrations; startup = an executable that references it, preferring one with `Microsoft.EntityFrameworkCore.Design`; provider = the one the project references). |
| `src/command_line.rs` | Options → `dotnet ef …` arguments, and all validation. The dialog's command preview comes from here, so it always matches what runs. |
| `src/runner.rs`, `src/output.rs` | Runs the command with `--prefix-output`, streams it to the **Entity Framework Core** Output tab, keeps `--json` data and errors apart. |
| `web/` | The dialog: plain HTML/CSS/JS, themed with the IDE's `--openidea-*` variables. |

Project paths are passed relative to the project root (the command's working directory), so the previewed command can be pasted into a terminal as is.

## Build and try it

Requires Rust (rustup) and the plugin tool:

```sh
cargo install --locked --git https://github.com/l0ng-ai/openidea --tag v0.1.56 ide-host --bin openidea-plugin
```

Then, in this folder:

```sh
cargo test                  # Rust unit tests against the SDK's mock host
openidea-plugin build       # wasm32-wasip2 component → dist/plugin.wasm, then `check`
openidea-plugin link        # load it in OpenIDEA from this folder
```

In OpenIDEA: **Settings › Plugins** › *Entity Framework Core Migrations* › **Review Permissions…** › **Allow**. Rebuild and use **Reload from disk** after changes.

The dialog page has its own headless test:

```sh
cd tests/web && npm install && npm test
```

## Publish

```sh
openidea-plugin keygen azrapps.key                     # once; keep it secret
openidea-plugin build
openidea-plugin pack . --key azrapps.key --publisher azrapps
```

Attach `azrapps.ef-core-migrations-0.1.1.oiplugin` to a GitHub release of this repository, then open a pull request in [l0ng-ai/openidea-plugins](https://github.com/l0ng-ai/openidea-plugins) adding `publishers/azrapps.toml` and `plugins/azrapps.ef-core-migrations.toml`. The plugin id's prefix (`azrapps.`) must be the publisher you sign with: change it in `plugin.toml` if you publish under another name.

## License

MIT
