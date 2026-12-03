# nuget-packages — OpenIDEA plugin

OpenIDEA (https://openidea.sh, github.com/l0ng-ai/openidea, plugin API `^1.19`, v0.1.56) plugin with a
Rider-style **NuGet** tool window. Plugin id `azrapps.nuget-packages`. Sibling of `../ef-core-migrations`
(same conventions). README.md has the module map, OVERVIEW.md the user-facing description.

## State (2026-12-02)

- Source complete; `cargo test` (31 tests, mock host), `tests/web` (jsdom) and clippy pass;
  `openidea-plugin build` produces `dist/plugin.wasm` and `check` passes.
- Not yet run inside OpenIDEA: tool window ↔ plugin messaging, picking the project from the
  Project view, and real installs are unverified end to end.

## Design decisions

- Everything through the `dotnet` CLI (no `net:` capability): it applies NuGet.Config sources and
  credentials (Mbs has a GitHub Packages feed), Central Package Management and global.json.
- SDK 10: `dotnet package add/remove/list --project`. Its old `dotnet remove <proj> package` form
  fails ("Could not find any project"), so the form follows `dotnet --version` (major ≥ 10).
  `dotnet package search` needs SDK ≥ 8.0.200.
- `dotnet add/package add --version` under CPM updates the central `PackageVersion` (verified);
  remove leaves the `PackageVersion` in place.
- Installed packages come from source (project files + nearest Directory.Packages.props /
  Directory.Build.props), not `dotnet list package`, so the window opens without a restore.
- Quick queries use `run_captured`; changes and the update check use `start_stream` + a cancellable
  task streaming to the "NuGet" Output channel. The SDK has no process events, so a run blocks
  other page messages: the update check is on demand.
- The page drops late answers by `seq`. Ids/versions are validated (`page::is_package_id`,
  `is_version`) before reaching dotnet; `openUrl` allows http(s) only, `openFile` only inside the root.
- MockHost doesn't record `start_stream` children; tests assert on the echoed command in the Output
  channel instead.
- `dotnet package search --exact-match` dies with an unhandled exception when any source fails
  (Mbs's GitHub Packages feed answers 401 without CLI credentials), losing every source's answer:
  versions are fetched one enabled source at a time (`--source <name>`), and
  `RunOutput::summary` reports an unhandled exception's message, not its last stack-trace line.
- Central versions: props files are read beside and above each project up to the IDE root
  (`find_files` + `read_file` probing). OpenIDEA confines plugin reads to the open root
  (`resolve_in_project` in ide-plugin/wit_host.rs), and the user opens Mbs at `Mbs/src` while
  `Directory.Packages.props` is in `Mbs/`. So when a project still has versionless references,
  `dotnet msbuild <proj> -getItem:PackageVersion -getItem:GlobalPackageReference` (SDK 8+, ~0.4 s)
  supplies the central versions with their defining file (at most 4 runs per scan). Version lookup
  tries every central file up the tree (nested props usually import the parent's). Files outside
  the root are shown as text, not links (the plugin can't open them).
- Sign In (`[[contributes.dialogs]] sign-in`): OpenIDEA secrets are write-only and only fill
  `{{secret:…}}` in HTTP headers, so they can't reach `dotnet`. Credentials go to the user-wide
  NuGet.Config (from `dotnet nuget config paths`) via `dotnet nuget update source <name>
  --store-password-in-clear-text --configfile <user config>`; fallback `nuget add source` when that
  file lacks the source. Verified on a stub feed: the name matches without case, and NuGet sends the
  credentials even when the repo config `<clear/>`s its sources. The password is never echoed
  (`runner::query`), and is scrubbed from error text.

## Testing

```sh
cargo test
cd tests/web && npm install && npm test
openidea-plugin build
```
