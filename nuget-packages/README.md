# NuGet Packages for OpenIDEA

Rider's **NuGet** tool window for [OpenIDEA](https://openidea.sh): installed packages per solution or project, search across the configured sources, versions, install / update / downgrade / remove per project, a solution-wide update check, and the package sources. What users see is in [OVERVIEW.md](OVERVIEW.md).

## Why it needs each permission

| Capability | Risk | Why |
| --- | --- | --- |
| `process:dotnet` | High | Every operation is a `dotnet` command: `package search` (with `--exact-match` for versions), `package add/remove/list --project` on SDK 10, `add/remove/list <project> package` before it, `msbuild -getItem:PackageVersion` (central versions in a `Directory.Packages.props` above the open folder, which the plugin may not read), `nuget list/enable/disable source`, and for **Sign in** `nuget config paths` + `nuget update source --store-password-in-clear-text --configfile <user NuGet.Config>` (`nuget add source` when that file lacks the source). The password goes only on that command line, never to the Output tab. The CLI applies `NuGet.Config` sources and credentials, so the plugin needs no network access. It runs nothing else. |
| `project.read` | Low | Reads project files and `Directory.Packages.props` / `Directory.Build.props`; opens them from the details pane. |
| `storage` | Low | The *Prerelease* checkbox. |

## How it works

```
Manage NuGet Packages ─► discovery (project files, props) ─► tool window (web/nuget.html)
                                                               │ search / details / install / remove
                                                               ▼ checkUpdates / sources / setSource
                 NuGet Output tab ◄── runner (dotnet …, cancellable task) ◄── cli
```

| Module | Role |
| --- | --- |
| `src/model.rs` | `DotnetProject`, `PackageRef` (version and where it is declared: project, central, inherited), `Solution`. |
| `src/discovery.rs` | A small MSBuild/XML reader: `PackageReference` (`Version`/`VersionOverride`, attribute or element), `PackageVersion` and `GlobalPackageReference` of the nearest `Directory.Packages.props`, `PackageReference`s of the nearest `Directory.Build.props`. No restore. |
| `src/cli.rs` | The command lines per SDK, and parsers for search, versions, `--outdated` JSON and the sources list; NuGet version order. |
| `src/runner.rs` | Quick queries with `run_captured`; changes and the update check streamed into the *NuGet* Output tab as a cancellable task. |
| `src/page.rs` | The page protocol; ids and versions are checked before they reach `dotnet`. |
| `web/` | The tool window (`nuget.*`) and the Sign In dialog (`signin.*`): plain HTML/CSS/JS, themed with the IDE's `--openidea-*` variables. |

Project paths are passed relative to the project root (the commands' working directory). A `dotnet` run blocks the plugin's other messages until it ends (the SDK has no process events), which is why the update check is a button rather than automatic.

## Build and try it

```sh
cargo test                  # Rust unit tests against the SDK's mock host
openidea-plugin build       # wasm32-wasip2 component → dist/plugin.wasm, then `check`
openidea-plugin link        # or Settings › Plugins › Install Plugin from Disk… on this folder
```

The tool window page has its own headless test:

```sh
cd tests/web && npm install && npm test
```

## License

MIT
