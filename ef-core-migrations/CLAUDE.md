# ef-core-migrations — OpenIDEA plugin

OpenIDEA (https://openidea.sh, source: github.com/l0ng-ai/openidea) plugin that brings Rider's
**Tools › Entity Framework Core** actions: Add Migration…, Remove Last Migration…, Generate SQL Script…,
Update Database…, Drop Database…, Scaffold DbContext….
Plugin id `azrapps.ef-core-migrations`, targets plugin API `^1.19` (OpenIDEA v0.1.56). Read README.md for
the module map and OVERVIEW.md for the user-facing description.

## Where this was left (handoff from a Claude chat session, 2026-12-02)

- Source is complete; `cargo test` (39 Rust tests on the SDK mock host) and the dialog page test
  (`tests/web`, jsdom) pass. Clippy is clean.
- **Not yet done: the WebAssembly build.** `dist/plugin.wasm` does not exist, so
  *Install Plugin from Disk…* fails with "dist/plugin.wasm is missing". The chat sandbox could not
  download the `wasm32-wasip2` std, so neither `openidea-plugin build` nor `openidea-plugin check` has
  run yet. The first build here is the real compile check for the wasm path.
- The manifest was checked by reading OpenIDEA's validators (ide-extension manifest.rs,
  ide-host plugins/ui_points.rs at v0.1.56), not by running `check`.
- Never run inside the IDE yet: the dialog ↔ plugin messaging, the background task and the Output tab
  are unverified end to end.

## Next steps

```sh
rustup target add wasm32-wasip2
cargo install --locked --git https://github.com/l0ng-ai/openidea --tag v0.1.56 ide-host --bin openidea-plugin
openidea-plugin build     # → dist/plugin.wasm, then runs `check`
openidea-plugin link      # or Settings › Plugins › Install Plugin from Disk…
```

Then in OpenIDEA: Settings › Plugins › Entity Framework Core Migrations › Review Permissions… › Allow,
and try the three actions on a real solution (Mbs is a good test: Oracle/PostgreSQL providers, several
projects). Fix whatever `build`/`check` reports first.

## Design decisions (keep unless there is a reason)

- Domain model first: `src/model.rs` (DotnetProject, DbContextType, Migration, Solution, Operation).
- Discovery reads sources, no build: `.csproj` parsing + Find in Files for `class … : …DbContext`
  (followed transitively through user base classes), `[Migration("…")]` and `[DbContext(typeof(…))]`.
- One web dialog page (`web/dialog.*`) serves six `[[contributes.dialogs]]`, laid out in Rider's
  groups (Common / Additional Options / Build Options / Execution); protocol is ready → init,
  preview → preview, submit (page closes itself), help (plugin opens a fixed docs URL), browse →
  browsed (plugin runs pick_directory/pick_file). All validation and the command preview live in
  `src/command_line.rs` so the preview always equals what runs.
- Drop Database always passes `--force` (EF's y/N prompt has no console) and asks `host::confirm`
  first unless `--dry-run`. Scaffold DbContext keeps its remembered options under its own storage key.
- Connections: `Name=ConnectionStrings:<key>` suggestions come from appsettings key names only;
  raw connection strings are masked in output and never stored.
- `dotnet ef … --no-color --prefix-output` (+ `--json` for add) runs via `host::start_stream` inside a
  cancellable `host::begin_task`; output goes to the "Entity Framework Core" Output channel.
- Project paths are passed relative to the project root. Connection strings are masked in output
  and never stored; `host::storage` keeps only projects/context/build options.
- Capabilities: `project.read`, `process:dotnet`, `storage` (with `[capabilities.reasons]`).

## Testing

```sh
cargo test
cd tests/web && npm install && npm test
```

## Publishing (later)

`openidea-plugin keygen azrapps.key`, `openidea-plugin pack . --key azrapps.key --publisher azrapps`, attach the
`.oiplugin` to a GitHub release, PR to github.com/l0ng-ai/openidea-plugins. The id prefix must match the
publisher name.
