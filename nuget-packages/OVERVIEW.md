NuGet package management without leaving the IDE, in a **NuGet** tool window like Rider's:

- **Installed packages** of the whole solution or one project, with their versions. Packages whose version comes from `Directory.Packages.props` (Central Package Management) or `Directory.Build.props` are marked, and link to that file.
- **Search** across every source in your `NuGet.Config`, private feeds included, with owners, downloads and description. A source that fails says why, without hiding the others.
- **A package's versions** and, per project, **Install**, **Update**, **Downgrade** and **Remove**; **Install in All Projects** and **Update All** when it applies to several.
- **Check for Updates**: a solution-wide `dotnet package list --outdated`; packages with a newer version show it in the list.
- **Sources** tab: the package sources that apply to the solution, enabled or disabled with a click.
- **Sign in…** to a source that refuses access (a private feed answering 401, GitHub Packages): username and password or token, saved in your user-wide NuGet.Config with `dotnet nuget update source`, so builds and the terminal use them too. For GitHub Packages that is your GitHub username and a classic token with `read:packages`. NuGet stores the password in clear text there on macOS and Linux.

Everything runs through the `dotnet` CLI, so `NuGet.Config` (sources and credentials), Central Package Management and `global.json` work exactly as on the command line. Changes and the update check run as background tasks you can cancel; their output goes to the **NuGet** tab of the Output tool window.

### Requirements

- The .NET SDK. Searching and listing versions need SDK 8.0.200 or later (`dotnet package search`); SDK 10 uses the `dotnet package add/remove/list` commands, older SDKs `dotnet add/remove/list package`.

### Where to find it

- Right-click a project in the **Project** view › **Manage NuGet Packages** (opens on that project).
- **Tools** › **Manage NuGet Packages for Solution**, the **NuGet** tool window, and **Find Action**.

### Permissions

| Capability | Why |
| --- | --- |
| `project.read` | Reads `.csproj`, `Directory.Packages.props` and `Directory.Build.props` to list each project's packages; opens them from the details pane. |
| `process:dotnet` | Runs `dotnet package search/add/remove/list`, `dotnet msbuild -getItem` (central versions above the open folder) and `dotnet nuget list/enable/disable/update source` (Sign In) in the project folder. Nothing else is run. |
| `storage` | Remembers whether prerelease versions are shown. |
