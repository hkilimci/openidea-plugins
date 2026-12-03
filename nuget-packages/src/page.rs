//! The conversation with the tool window page (`web/nuget.html`).
//!
//! Page → plugin: `ready`, `refresh`, `prerelease`, `search`, `details`,
//! `install`, `remove`, `checkUpdates`, `sources`, `setSource`, `openUrl`,
//! `openFile`, `showLog`. Plugin → page: `init`, `projects`, `filter`,
//! `searchResults`, `details`, `updates`, `sources`, `done`. Searches and
//! details carry the page's `seq`, so a late answer to an older question is
//! dropped.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::cli::{Details, Outdated, Source, SourceResult};
use crate::model::{DotnetProject, Solution};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PageMessage {
    Ready,
    Refresh,
    /// The *Prerelease* checkbox, remembered.
    Prerelease {
        on: bool,
    },
    Search {
        query: String,
        #[serde(default)]
        prerelease: bool,
        #[serde(default)]
        seq: u64,
    },
    Details {
        id: String,
        #[serde(default)]
        prerelease: bool,
        #[serde(default)]
        seq: u64,
    },
    /// Install, or change the version (update or downgrade), in these projects.
    Install {
        id: String,
        version: String,
        projects: Vec<String>,
    },
    Remove {
        id: String,
        projects: Vec<String>,
    },
    CheckUpdates {
        #[serde(default)]
        prerelease: bool,
    },
    Sources,
    SetSource {
        name: String,
        enabled: bool,
    },
    OpenUrl {
        url: String,
    },
    /// A project file or props file, from the details pane.
    OpenFile {
        path: String,
    },
    ShowLog,
    /// Opens the sign-in dialog for a source that refused the CLI.
    SignIn {
        source: String,
    },
}

/// The sign-in dialog (`web/signin.html`) → plugin.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SignInMessage {
    Ready,
    Submit { username: String, password: String },
    /// GitHub's page for a new token with the `read:packages` scope.
    CreateToken,
}

/// Where a GitHub Packages user creates the token the feed wants.
pub const GITHUB_TOKEN_URL: &str =
    "https://github.com/settings/tokens/new?scopes=read:packages&description=NuGet%20packages";

pub fn is_github_feed(url: &str) -> bool {
    url.to_ascii_lowercase().contains("nuget.pkg.github.com")
}

pub fn sign_in_init(source: &str, url: &str, user_config: Option<&str>) -> String {
    json!({
        "type": "init",
        "source": source,
        "url": url,
        "userConfig": user_config,
        "github": is_github_feed(url),
    })
    .to_string()
}

pub fn sign_in_result(error: Option<&str>) -> String {
    json!({ "type": "result", "ok": error.is_none(), "error": error }).to_string()
}

pub fn signed_in_message(source: &str) -> String {
    json!({ "type": "signedIn", "source": source }).to_string()
}

/// A username or token as a command-line argument: no line breaks or control characters.
pub fn is_credential(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 4096 && !value.chars().any(char::is_control)
}

/// A NuGet package id: letters, digits, `.`, `_`, `-`.
pub fn is_package_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 100
        && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !id.starts_with(['.', '-'])
}

/// A version or range as `--version` takes it (`4.4.1`, `1.0.0-rc.1+build`, `[1.0,2.0)`, `1.*`).
pub fn is_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 100
        && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '*' | '[' | ']' | '(' | ')' | ','))
        && v.chars().any(|c| c.is_ascii_digit())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Init<'a> {
    r#type: &'static str,
    root: &'a str,
    projects: &'a [DotnetProject],
    solution_file: Option<&'a str>,
    sdk: &'a str,
    can_search: bool,
    /// The project to show (`""`: the whole solution).
    filter: &'a str,
    prerelease: bool,
}

pub fn init_message(root: &str, solution: &Solution, sdk: &str, can_search: bool, filter: &str, prerelease: bool) -> String {
    let init = Init {
        r#type: "init",
        root,
        projects: &solution.projects,
        solution_file: solution.solution_file.as_deref(),
        sdk,
        can_search,
        filter,
        prerelease,
    };
    serde_json::to_string(&init).expect("plain data serializes")
}

pub fn projects_message(solution: &Solution) -> String {
    json!({ "type": "projects", "projects": solution.projects }).to_string()
}

pub fn filter_message(project: &str) -> String {
    json!({ "type": "filter", "project": project }).to_string()
}

pub fn search_message(seq: u64, sources: &[SourceResult], problems: &[String]) -> String {
    json!({ "type": "searchResults", "seq": seq, "sources": sources, "problems": problems }).to_string()
}

pub fn search_failed(seq: u64, error: &str) -> String {
    json!({ "type": "searchResults", "seq": seq, "sources": [], "problems": [error] }).to_string()
}

pub fn details_message(seq: u64, details: &Details) -> String {
    json!({ "type": "details", "seq": seq, "details": details }).to_string()
}

pub fn details_failed(seq: u64, id: &str, error: &str) -> String {
    let details = Details { id: id.to_owned(), problems: vec![error.to_owned()], ..Details::default() };
    details_message(seq, &details)
}

pub fn updates_message(outdated: &[Outdated], problems: &[String], cancelled: bool) -> String {
    json!({ "type": "updates", "outdated": outdated, "problems": problems, "cancelled": cancelled }).to_string()
}

pub fn sources_message(sources: &[Source], error: Option<&str>) -> String {
    json!({ "type": "sources", "sources": sources, "error": error }).to_string()
}

/// A change finished; the page leaves its busy state.
pub fn done_message(ok: bool) -> String {
    json!({ "type": "done", "ok": ok }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_page_messages() {
        let m: PageMessage = serde_json::from_str(
            r#"{"type":"install","id":"Serilog","version":"4.4.1","projects":["/repo/A.csproj"]}"#,
        )
        .unwrap();
        assert_eq!(
            m,
            PageMessage::Install { id: "Serilog".into(), version: "4.4.1".into(), projects: vec!["/repo/A.csproj".into()] }
        );
        let s: PageMessage = serde_json::from_str(r#"{"type":"search","query":"seri"}"#).unwrap();
        assert_eq!(s, PageMessage::Search { query: "seri".into(), prerelease: false, seq: 0 });
        assert_eq!(serde_json::from_str::<PageMessage>(r#"{"type":"checkUpdates"}"#).unwrap(), PageMessage::CheckUpdates {
            prerelease: false
        });
    }

    #[test]
    fn ids_and_versions_are_checked_before_they_reach_dotnet() {
        assert!(is_package_id("Microsoft.EntityFrameworkCore.Design"));
        assert!(is_package_id("Npgsql.EntityFrameworkCore.PostgreSQL"));
        assert!(!is_package_id("--source"));
        assert!(!is_package_id("a b"));
        assert!(is_version("4.4.1") && is_version("1.0.0-rc.1+abc") && is_version("[1.0,2.0)") && is_version("1.*"));
        assert!(!is_version("") && !is_version("latest") && !is_version("1.0 --source x"));
    }
}
