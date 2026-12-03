//! The `dotnet` command lines the plugin runs, and what it reads from their
//! output. The CLI resolves `NuGet.Config` (sources, credentials) and Central
//! Package Management itself, so the plugin needs no network access of its own.
//!
//! SDK 10 moved the package commands to `dotnet package add/remove/list
//! --project`; its old `dotnet remove <project> package` form no longer finds
//! the project, so the form follows the SDK major version.

use serde::{Deserialize, Serialize};

/// `10.0.203` → 10; `None` when unreadable.
pub fn sdk_major(version_output: &str) -> Option<u32> {
    version_output.trim().lines().last()?.trim().split('.').next()?.parse().ok()
}

/// Whether `dotnet package search` exists (SDK 8.0.2xx and later).
pub fn has_package_search(version_output: &str) -> bool {
    let v = version_output.trim();
    let mut parts = v.split(['.', '-']).map(|p| p.parse::<u32>().unwrap_or(0));
    let (major, _minor, patch) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    major > 8 || (major == 8 && patch >= 200)
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_owned()).collect()
}

/// `dotnet package search <query>` with descriptions, all configured sources.
pub fn search(query: &str, prerelease: bool, take: u32) -> Vec<String> {
    let take = take.to_string();
    let mut args = strings(&["package", "search", query, "--format", "json", "--verbosity", "detailed", "--take", &take]);
    if prerelease {
        args.push("--prerelease".into());
    }
    args
}

/// Every version of one package, with its description. One source at a time:
/// an exact-match search ends with an unhandled exception when any source
/// fails (a feed answering 401, say), losing the other sources' answers.
pub fn versions(id: &str, prerelease: bool, source: Option<&str>) -> Vec<String> {
    let mut args = strings(&["package", "search", id, "--exact-match", "--format", "json", "--verbosity", "detailed"]);
    if let Some(source) = source {
        args.extend(["--source".to_owned(), source.to_owned()]);
    }
    if prerelease {
        args.push("--prerelease".into());
    }
    args
}

/// Adds the package, or changes its version (the central `PackageVersion`
/// under Central Package Management). `project` is relative to the root.
pub fn add(sdk_major: u32, project: &str, id: &str, version: &str) -> Vec<String> {
    if sdk_major >= 10 {
        strings(&["package", "add", id, "--version", version, "--project", project])
    } else {
        strings(&["add", project, "package", id, "--version", version])
    }
}

pub fn remove(sdk_major: u32, project: &str, id: &str) -> Vec<String> {
    if sdk_major >= 10 {
        strings(&["package", "remove", id, "--project", project])
    } else {
        strings(&["remove", project, "package", id])
    }
}

/// Outdated top-level packages of a project or solution, as JSON.
pub fn outdated(sdk_major: u32, target: &str, prerelease: bool) -> Vec<String> {
    let mut args = if sdk_major >= 10 {
        strings(&["package", "list", "--project", target])
    } else {
        strings(&["list", target, "package"])
    };
    args.extend(strings(&["--outdated", "--format", "json"]));
    if prerelease {
        args.push("--include-prerelease".into());
    }
    args
}

/// The central package versions MSBuild evaluates for one project (SDK 8+).
pub fn evaluate_central(project: &str) -> Vec<String> {
    strings(&["msbuild", project, "-getItem:PackageVersion", "-getItem:GlobalPackageReference"])
}

pub fn list_sources() -> Vec<String> {
    strings(&["nuget", "list", "source", "--format", "detailed"])
}

/// The NuGet.Config files in effect, nearest first, one per line.
pub fn config_paths() -> Vec<String> {
    strings(&["nuget", "config", "paths"])
}

/// The user-wide NuGet.Config among `dotnet nuget config paths` (`~/.nuget/NuGet/NuGet.Config`,
/// `%AppData%\NuGet\NuGet.Config`): credentials there serve every solution and the terminal,
/// and stay out of the repository.
pub fn user_config(paths_output: &str) -> Option<String> {
    paths_output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .find(|l| l.replace('\\', "/").to_ascii_lowercase().ends_with("/nuget/nuget.config"))
        .map(str::to_owned)
}

/// Stores credentials for source `name` in `config`. The name is matched
/// without case; the credentials are kept under `name` as given.
pub fn store_credentials(name: &str, username: &str, password: &str, config: &str) -> Vec<String> {
    strings(&[
        "nuget", "update", "source", name, "--username", username, "--password", password,
        "--store-password-in-clear-text", "--configfile", config,
    ])
}

/// When `config` doesn't list the source yet: adds it there with the credentials.
pub fn add_source_with_credentials(name: &str, url: &str, username: &str, password: &str, config: &str) -> Vec<String> {
    strings(&[
        "nuget", "add", "source", url, "--name", name, "--username", username, "--password", password,
        "--store-password-in-clear-text", "--configfile", config,
    ])
}

/// Whether `dotnet nuget update source` failed because the file lacks the source.
pub fn source_not_in_config(output: &str) -> bool {
    let lower = output.to_ascii_lowercase();
    lower.contains("unable to find any package source") || lower.contains("unable to find")
}

pub fn set_source_enabled(name: &str, enabled: bool) -> Vec<String> {
    strings(&["nuget", if enabled { "enable" } else { "disable" }, "source", name])
}

// ---------------------------------------------------------------------------
// Output

/// One package of a search result.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Found {
    pub id: String,
    /// `latestVersion` of a search, `version` of an exact match.
    #[serde(alias = "version")]
    pub latest_version: String,
    pub description: String,
    pub owners: String,
    pub total_downloads: u64,
    pub project_url: String,
}

/// What one source returned, or why it couldn't.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceResult {
    pub source: String,
    pub packages: Vec<Found>,
    /// The source's error, if any.
    pub problem: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SearchJson {
    problems: Vec<Problem>,
    #[serde(rename = "searchResult")]
    search_result: Vec<SourceJson>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SourceJson {
    #[serde(rename = "sourceName")]
    source_name: String,
    packages: Vec<Found>,
    problems: Vec<Problem>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Problem {
    text: String,
}

/// The JSON object in `text` (the CLI may print lines before it).
fn json_object(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    text.get(start..=end)
}

/// Results per source, and problems that concern the whole search.
pub fn parse_search(stdout: &str) -> Result<(Vec<SourceResult>, Vec<String>), String> {
    let json = json_object(stdout).ok_or_else(|| first_line(stdout, "dotnet package search printed no results."))?;
    let parsed: SearchJson = serde_json::from_str(json).map_err(|e| format!("Unexpected search output: {e}"))?;
    let sources = parsed
        .search_result
        .into_iter()
        .map(|s| SourceResult {
            problem: s.problems.first().map(|p| p.text.clone()),
            source: s.source_name,
            packages: s.packages,
        })
        .collect();
    Ok((sources, parsed.problems.into_iter().map(|p| p.text).collect()))
}

/// A package's versions across sources, newest first, with the details of the newest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Details {
    pub id: String,
    pub versions: Vec<VersionInfo>,
    pub description: String,
    pub project_url: String,
    /// Sources that failed, with their error.
    pub problems: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionInfo {
    pub version: String,
    pub source: String,
}

pub fn parse_details(id: &str, stdout: &str) -> Result<Details, String> {
    let (sources, problems) = parse_search(stdout)?;
    Ok(details_from(id, &sources, problems))
}

/// The details of `id` from the exact-match results of one or more sources.
pub fn details_from(id: &str, sources: &[SourceResult], mut problems: Vec<String>) -> Details {
    let mut details = Details { id: id.to_owned(), ..Details::default() };
    for s in sources {
        if let Some(p) = &s.problem {
            problems.push(format!("{}: {p}", s.source));
        }
        for f in &s.packages {
            if !f.id.eq_ignore_ascii_case(id) {
                continue;
            }
            if !details.versions.iter().any(|v| v.version.eq_ignore_ascii_case(&f.latest_version)) {
                details.versions.push(VersionInfo { version: f.latest_version.clone(), source: s.source.clone() });
            }
            details.id = f.id.clone();
        }
    }
    details.versions.sort_by(|a, b| compare_versions(&b.version, &a.version));
    // The newest version's description and URL (each version carries its own).
    if let Some(newest) = details.versions.first().map(|v| v.version.clone())
        && let Some(f) = sources
            .iter()
            .flat_map(|s| s.packages.iter())
            .find(|f| f.id.eq_ignore_ascii_case(id) && f.latest_version == newest)
    {
        details.description = f.description.clone();
        details.project_url = f.project_url.clone();
    }
    details.problems = problems;
    details
}

/// An installed package with a newer version, per project.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outdated {
    /// Project file, as the CLI prints it (absolute).
    pub project: String,
    pub id: String,
    pub resolved: String,
    pub latest: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ListJson {
    projects: Vec<ListProject>,
    problems: Vec<ListProblem>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ListProject {
    path: String,
    frameworks: Vec<ListFramework>,
    problems: Vec<ListProblem>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ListFramework {
    #[serde(rename = "topLevelPackages")]
    top_level_packages: Vec<ListPackage>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ListPackage {
    id: String,
    #[serde(rename = "resolvedVersion")]
    resolved_version: String,
    #[serde(rename = "latestVersion")]
    latest_version: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ListProblem {
    text: String,
}

/// The outdated packages (one entry per project and package) and the problems reported.
pub fn parse_outdated(stdout: &str) -> Result<(Vec<Outdated>, Vec<String>), String> {
    let json = json_object(stdout).ok_or_else(|| first_line(stdout, "The update check printed no results."))?;
    let parsed: ListJson = serde_json::from_str(json).map_err(|e| format!("Unexpected list output: {e}"))?;
    let mut out: Vec<Outdated> = Vec::new();
    let mut problems: Vec<String> = parsed.problems.into_iter().map(|p| p.text).collect();
    for p in parsed.projects {
        problems.extend(p.problems.into_iter().map(|q| q.text));
        for f in p.frameworks {
            for pkg in f.top_level_packages {
                let newer = !pkg.latest_version.is_empty()
                    && compare_versions(&pkg.latest_version, &pkg.resolved_version).is_gt();
                let seen = out.iter().any(|o| o.project == p.path && o.id.eq_ignore_ascii_case(&pkg.id));
                if newer && !seen {
                    out.push(Outdated {
                        project: crate::paths::normalize(&p.path),
                        id: pkg.id,
                        resolved: pkg.resolved_version,
                        latest: pkg.latest_version,
                    });
                }
            }
        }
    }
    Ok((out, problems))
}

/// A package source from `dotnet nuget list source --format detailed`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub name: String,
    pub url: String,
    pub enabled: bool,
}

/// ```text
///   1.  nuget.org [Enabled]
///       https://api.nuget.org/v3/index.json
/// ```
pub fn parse_sources(stdout: &str) -> Vec<Source> {
    let mut out: Vec<Source> = Vec::new();
    let mut lines = stdout.lines().map(str::trim).peekable();
    while let Some(line) = lines.next() {
        let Some((number, rest)) = line.split_once('.') else {
            continue;
        };
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let rest = rest.trim();
        let (name, state) = match (rest.rfind('['), rest.ends_with(']')) {
            (Some(i), true) => (rest[..i].trim(), &rest[i + 1..rest.len() - 1]),
            _ => (rest, ""),
        };
        let url = match lines.peek() {
            Some(next) if !next.is_empty() && !next.split_once('.').is_some_and(|(n, _)| n.bytes().all(|b| b.is_ascii_digit()) && !n.is_empty()) => {
                lines.next().unwrap_or_default().to_owned()
            }
            _ => String::new(),
        };
        out.push(Source {
            name: name.to_owned(),
            url,
            enabled: !state.to_ascii_lowercase().contains("disabled"),
        });
    }
    out
}

fn first_line(text: &str, fallback: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map_or_else(|| fallback.to_owned(), str::to_owned)
}

/// NuGet version order: numeric parts, then a prerelease sorts before its release.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let split = |v: &str| -> (Vec<u64>, Option<String>) {
        let v = v.trim().split('+').next().unwrap_or("");
        let (main, pre) = match v.split_once('-') {
            Some((m, p)) => (m, Some(p.to_ascii_lowercase())),
            None => (v, None),
        };
        let mut nums: Vec<u64> = main.split('.').map(|n| n.parse().unwrap_or(0)).collect();
        while nums.len() < 4 {
            nums.push(0);
        }
        (nums, pre)
    };
    let (an, ap) = split(a);
    let (bn, bp) = split(b);
    an.cmp(&bn).then_with(|| match (ap, bp) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(x), Some(y)) => compare_prerelease(&x, &y),
    })
}

fn compare_prerelease(a: &str, b: &str) -> std::cmp::Ordering {
    for (x, y) in a.split('.').zip(b.split('.')) {
        let o = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(m), Ok(n)) => m.cmp(&n),
            (Ok(_), Err(_)) => std::cmp::Ordering::Less,
            (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
            _ => x.cmp(y),
        };
        if o.is_ne() {
            return o;
        }
    }
    a.split('.').count().cmp(&b.split('.').count())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering::*;

    #[test]
    fn command_lines_follow_the_sdk() {
        assert_eq!(
            add(10, "src/Api/Api.csproj", "Serilog", "4.4.1").join(" "),
            "package add Serilog --version 4.4.1 --project src/Api/Api.csproj"
        );
        assert_eq!(
            add(9, "src/Api/Api.csproj", "Serilog", "4.4.1").join(" "),
            "add src/Api/Api.csproj package Serilog --version 4.4.1"
        );
        assert_eq!(remove(10, "A.csproj", "X").join(" "), "package remove X --project A.csproj");
        assert_eq!(remove(8, "A.csproj", "X").join(" "), "remove A.csproj package X");
        assert_eq!(
            outdated(10, "Mbs.sln", true).join(" "),
            "package list --project Mbs.sln --outdated --format json --include-prerelease"
        );
        assert_eq!(outdated(9, "Mbs.sln", false).join(" "), "list Mbs.sln package --outdated --format json");
        assert_eq!(sdk_major("10.0.203\n"), Some(10));
        assert!(has_package_search("8.0.204") && has_package_search("10.0.100") && !has_package_search("8.0.100"));
    }

    #[test]
    fn reads_search_results_per_source() {
        let out = r#"{
  "version": 2,
  "problems": [],
  "searchResult": [
    { "sourceName": "nuget.org", "packages": [
        { "id": "Serilog", "latestVersion": "4.4.1", "totalDownloads": 3720839547, "owners": "serilog",
          "description": "Simple .NET logging", "projectUrl": "https://serilog.net/" } ] },
    { "sourceName": "Company", "problems": [ { "text": "Failed to retrieve metadata", "problemType": "Error" } ], "packages": [] }
  ]
}"#;
        let (sources, problems) = parse_search(out).unwrap();
        assert!(problems.is_empty());
        assert_eq!(sources[0].packages[0].latest_version, "4.4.1");
        assert_eq!(sources[0].packages[0].total_downloads, 3720839547);
        assert_eq!(sources[1].problem.as_deref(), Some("Failed to retrieve metadata"));
        assert!(parse_search("error: Unrecognized command").unwrap_err().contains("Unrecognized"));
    }

    #[test]
    fn details_list_versions_newest_first() {
        let out = r#"{"version":2,"problems":[],"searchResult":[
          {"sourceName":"nuget.org","packages":[
            {"id":"Serilog","version":"3.1.0","description":"old","projectUrl":"http://old"},
            {"id":"Serilog","version":"4.0.0-dev-1","description":"pre"},
            {"id":"Serilog","version":"4.0.0","description":"Simple .NET logging","projectUrl":"https://serilog.net/"},
            {"id":"Serilog","version":"10.0.0-beta","description":"beta"}]},
          {"sourceName":"mirror","packages":[{"id":"serilog","version":"4.0.0"}]}]}"#;
        let d = parse_details("Serilog", out).unwrap();
        let versions: Vec<&str> = d.versions.iter().map(|v| v.version.as_str()).collect();
        assert_eq!(versions, ["10.0.0-beta", "4.0.0", "4.0.0-dev-1", "3.1.0"]);
        assert_eq!(d.versions[1].source, "nuget.org");
        assert_eq!(d.description, "beta");
    }

    #[test]
    fn reads_outdated_packages() {
        let out = r#"{
  "version": 1,
  "parameters": "--outdated",
  "projects": [
    { "path": "/repo/src/Lib/Lib.csproj",
      "frameworks": [
        { "framework": "net8.0", "topLevelPackages": [
            { "id": "Serilog", "requestedVersion": "4.0.0", "resolvedVersion": "4.0.0", "latestVersion": "4.4.1" },
            { "id": "Polly", "requestedVersion": "8.4.0", "resolvedVersion": "8.4.0", "latestVersion": "8.4.0" } ] },
        { "framework": "net9.0", "topLevelPackages": [
            { "id": "Serilog", "requestedVersion": "4.0.0", "resolvedVersion": "4.0.0", "latestVersion": "4.4.1" } ] } ] },
    { "path": "/repo/src/Api/Api.csproj", "problems": [ { "level": "error", "text": "NU1301: Unable to load the service index" } ] }
  ]
}"#;
        let (outdated, problems) = parse_outdated(out).unwrap();
        assert_eq!(
            outdated,
            [Outdated {
                project: "/repo/src/Lib/Lib.csproj".into(),
                id: "Serilog".into(),
                resolved: "4.0.0".into(),
                latest: "4.4.1".into()
            }]
        );
        assert_eq!(problems, ["NU1301: Unable to load the service index"]);
    }

    #[test]
    fn reads_sources() {
        let out = "Registered Sources:\n  1.  nuget.org [Enabled]\n      https://api.nuget.org/v3/index.json\n  2.  Company Feed [Disabled]\n      https://nuget.pkg.github.com/acme/index.json\n  3.  local\n      /Users/me/local.nuget\n";
        assert_eq!(
            parse_sources(out),
            [
                Source { name: "nuget.org".into(), url: "https://api.nuget.org/v3/index.json".into(), enabled: true },
                Source {
                    name: "Company Feed".into(),
                    url: "https://nuget.pkg.github.com/acme/index.json".into(),
                    enabled: false
                },
                Source { name: "local".into(), url: "/Users/me/local.nuget".into(), enabled: true },
            ]
        );
    }

    #[test]
    fn orders_versions_like_nuget() {
        assert_eq!(compare_versions("4.4.1", "4.10.0"), Less);
        assert_eq!(compare_versions("4.0.0", "4.0.0-rc.1"), Greater);
        assert_eq!(compare_versions("4.0.0-rc.2", "4.0.0-rc.10"), Less);
        assert_eq!(compare_versions("4.0", "4.0.0.0"), Equal);
        assert_eq!(compare_versions("1.0.0+abc", "1.0.0"), Equal);
    }

    #[test]
    fn credentials_go_to_the_user_config() {
        let paths = "/Users/me/RiderProjects/Mbs/NuGet.Config\n/Users/me/.nuget/NuGet/NuGet.Config\n";
        assert_eq!(user_config(paths).as_deref(), Some("/Users/me/.nuget/NuGet/NuGet.Config"));
        assert_eq!(
            user_config("C:\\src\\Mbs\\nuget.config\r\nC:\\Users\\me\\AppData\\Roaming\\NuGet\\NuGet.Config\r\n").as_deref(),
            Some("C:\\Users\\me\\AppData\\Roaming\\NuGet\\NuGet.Config")
        );
        assert_eq!(user_config("/repo/NuGet.Config\n"), None);
        assert_eq!(
            store_credentials("Feed", "me", "tok", "/u/NuGet.Config").join(" "),
            "nuget update source Feed --username me --password tok --store-password-in-clear-text --configfile /u/NuGet.Config"
        );
        assert!(source_not_in_config("error: Unable to find any package source(s) matching name: Feed."));
    }
}
