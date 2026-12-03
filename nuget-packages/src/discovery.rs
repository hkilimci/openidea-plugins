//! Finds the solution's projects and their package references from source,
//! without a restore: project files, `Directory.Packages.props` (Central
//! Package Management) and `Directory.Build.props`.
//!
//! The parsers are plain functions over text; [`discover`] feeds them from the
//! IDE project (`find_files`, `read_file`).

use std::collections::BTreeMap;

use openidea_plugin::Error;
use openidea_plugin::host::Project;

use crate::model::{DotnetProject, Origin, PackageRef, Solution};
use crate::paths;

const MAX_FILES: u32 = 2000;
const CENTRAL: &str = "Directory.Packages.props";
const BUILD_PROPS: &str = "Directory.Build.props";

// ---------------------------------------------------------------------------
// A small XML reader: MSBuild files are simple enough for it.

/// One element: its attributes and the XML inside it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Element {
    pub attrs: Attributes,
    pub inner: String,
}

impl Element {
    /// An attribute, its name matched without case as MSBuild does.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// The text of a child element (`<Version>1.0</Version>`), trimmed.
    pub fn child(&self, name: &str) -> Option<String> {
        elements(&self.inner, name)
            .into_iter()
            .next()
            .map(|e| decode(e.inner.trim()))
            .filter(|t| !t.is_empty())
    }

    /// The attribute, else the child element of that name.
    pub fn value(&self, name: &str) -> Option<String> {
        self.attr(name)
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .or_else(|| self.child(name))
    }
}

fn strip_xml_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        match rest[start..].find("-->") {
            Some(end) => rest = &rest[start + end + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

fn decode(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The elements named `name` (without case), in document order. Comments are ignored.
pub fn elements(text: &str, name: &str) -> Vec<Element> {
    let text = strip_xml_comments(text);
    let lower = text.to_ascii_lowercase();
    let open = format!("<{}", name.to_ascii_lowercase());
    let close = format!("</{}", name.to_ascii_lowercase());
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = lower[from..].find(&open) {
        let at = from + i;
        let after = at + open.len();
        from = after;
        // `<PackageReference` but not `<PackageReferenceX`.
        if !lower[after..]
            .chars()
            .next()
            .is_some_and(|c| c.is_whitespace() || c == '/' || c == '>')
        {
            continue;
        }
        let Some((attrs, end, self_closing)) = attributes(&text[after..]) else {
            break;
        };
        let body_start = after + end;
        let inner = if self_closing {
            String::new()
        } else {
            match lower[body_start..].find(&close) {
                Some(j) => {
                    from = body_start + j;
                    text[body_start..body_start + j].to_owned()
                }
                None => String::new(),
            }
        };
        out.push(Element { attrs, inner });
    }
    out
}

/// An element's attributes, in order.
type Attributes = Vec<(String, String)>;

/// Attributes up to the end of the start tag: `(attributes, bytes read, self-closing)`.
fn attributes(tag: &str) -> Option<(Attributes, usize, bool)> {
    let bytes = tag.as_bytes();
    let mut attrs = Vec::new();
    let mut i = 0;
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        match bytes.get(i)? {
            b'>' => return Some((attrs, i + 1, false)),
            b'/' if bytes.get(i + 1) == Some(&b'>') => return Some((attrs, i + 2, true)),
            _ => {}
        }
        let name_start = i;
        while i < bytes.len() && !matches!(bytes[i], b'=' | b'>' | b'/') && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name = tag[name_start..i].to_owned();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) != Some(&b'=') {
            if name.is_empty() {
                i += 1;
            }
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let quote = *bytes.get(i)?;
        if quote != b'"' && quote != b'\'' {
            continue;
        }
        let value_start = i + 1;
        let len = tag[value_start..].find(quote as char)?;
        attrs.push((name, decode(&tag[value_start..value_start + len])));
        i = value_start + len + 1;
    }
}

// ---------------------------------------------------------------------------
// MSBuild files

/// `(id, version)` of the `PackageReference`s with `Include` (not `Update`/`Remove`);
/// `VersionOverride` wins over `Version`.
pub fn package_references(text: &str) -> Vec<(String, String)> {
    elements(text, "PackageReference")
        .into_iter()
        .filter_map(|e| {
            let id = e.attr("Include")?.trim().to_owned();
            if id.is_empty() || id.contains("$(") {
                return None;
            }
            let version = e.value("VersionOverride").or_else(|| e.value("Version")).unwrap_or_default();
            Some((id, version))
        })
        .collect()
}

/// What a `Directory.Packages.props` declares.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CentralVersions {
    /// `PackageVersion`: id → version.
    pub versions: Vec<(String, String)>,
    /// `GlobalPackageReference`: referenced by every project under it.
    pub global: Vec<(String, String)>,
}

impl CentralVersions {
    pub fn version(&self, id: &str) -> Option<&str> {
        self.versions
            .iter()
            .find(|(i, _)| i.eq_ignore_ascii_case(id))
            .map(|(_, v)| v.as_str())
    }
}

pub fn parse_central(text: &str) -> CentralVersions {
    let pairs = |name: &str| {
        elements(text, name)
            .into_iter()
            .filter_map(|e| Some((e.attr("Include")?.trim().to_owned(), e.value("Version").unwrap_or_default())))
            .filter(|(id, _)| !id.is_empty())
            .collect()
    };
    CentralVersions {
        versions: pairs("PackageVersion"),
        global: pairs("GlobalPackageReference"),
    }
}

/// `TargetFramework`/`TargetFrameworks`, without MSBuild properties.
pub fn target_frameworks(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in ["TargetFrameworks", "TargetFramework"] {
        for e in elements(text, name) {
            for tfm in e.inner.split(';').map(str::trim) {
                if !tfm.is_empty() && !tfm.contains("$(") && !out.iter().any(|t| t == tfm) {
                    out.push(tfm.to_owned());
                }
            }
        }
    }
    out
}

/// `dir` and every directory above it, nearest first.
fn all_ancestors(dir: &str) -> Vec<String> {
    let mut out = vec![dir.to_owned()];
    let mut dir = dir.to_owned();
    loop {
        let parent = paths::parent(&dir).to_owned();
        if parent == dir || parent.is_empty() {
            return out;
        }
        out.push(parent.clone());
        dir = parent;
    }
}

/// The nearest `file_name` at or above `dir` among `known` (absolute paths),
/// as MSBuild looks for it: above the IDE project's root too.
fn nearest<'a, V>(dir: &str, file_name: &str, known: &'a BTreeMap<String, V>) -> Option<(&'a str, &'a V)> {
    let mut dir = dir.to_owned();
    loop {
        let candidate = paths::join(&dir, file_name);
        if let Some((path, value)) = known.get_key_value(&candidate) {
            return Some((path.as_str(), value));
        }
        let parent = paths::parent(&dir).to_owned();
        if parent == dir || parent.is_empty() {
            return None;
        }
        dir = parent;
    }
}

/// One project with its references resolved against the props files around it.
pub fn resolve_project(
    path: &str,
    text: &str,
    root: &str,
    central_files: &BTreeMap<String, CentralVersions>,
    build_files: &BTreeMap<String, String>,
) -> DotnetProject {
    let path = paths::normalize(path);
    let root = paths::normalize(root);
    let dir = paths::parent(&path).to_owned();
    // The nearest central file, then the ones above it: a nested
    // Directory.Packages.props usually imports its parent's.
    let centrals: Vec<(&str, &CentralVersions)> = all_ancestors(&dir)
        .iter()
        .filter_map(|d| central_files.get_key_value(&paths::join(d, CENTRAL)))
        .map(|(p, c)| (p.as_str(), c))
        .collect();
    let central = centrals.first().copied();
    let central_version = |id: &str| centrals.iter().find_map(|(p, c)| Some((*p, c.version(id)?)));

    let mut packages: Vec<PackageRef> = Vec::new();
    let mut add = |r: PackageRef| {
        if !packages.iter().any(|p| p.id.eq_ignore_ascii_case(&r.id)) {
            packages.push(r);
        }
    };
    for (id, version) in package_references(text) {
        let r = if !version.is_empty() {
            PackageRef { id, version, origin: Origin::Project, declared_in: path.clone() }
        } else if let Some((file, v)) = central_version(&id) {
            PackageRef { id, version: v.to_owned(), origin: Origin::Central, declared_in: file.to_owned() }
        } else {
            PackageRef { id, version, origin: Origin::Project, declared_in: path.clone() }
        };
        add(r);
    }
    if let Some((file, props)) = nearest(&dir, BUILD_PROPS, build_files) {
        for (id, version) in package_references(props) {
            let version = if version.is_empty() {
                central_version(&id).map(|(_, v)| v.to_owned()).unwrap_or_default()
            } else {
                version
            };
            add(PackageRef { id, version, origin: Origin::Inherited, declared_in: file.to_owned() });
        }
    }
    if let Some((file, c)) = central {
        for (id, version) in &c.global {
            add(PackageRef {
                id: id.clone(),
                version: version.clone(),
                origin: Origin::Inherited,
                declared_in: file.to_owned(),
            });
        }
    }
    packages.sort_by_key(|p| p.id.to_ascii_lowercase());

    DotnetProject {
        name: paths::stem(&path).to_owned(),
        relative_path: paths::relative_to(&path, &root).to_owned(),
        target_frameworks: target_frameworks(text),
        packages,
        path,
    }
}

fn in_build_output(path: &str) -> bool {
    let p = paths::normalize(path);
    p.contains("/bin/") || p.contains("/obj/") || p.contains("/node_modules/")
}

/// Reads every file matching `glob` (outside build output) into path → text.
fn read_all(project: &Project, glob: &str) -> Result<BTreeMap<String, String>, Error> {
    let mut out = BTreeMap::new();
    for file in project.find_files(glob, MAX_FILES)? {
        if in_build_output(&file) {
            continue;
        }
        match project.read_file(&file) {
            Ok(text) => {
                out.insert(paths::normalize(&file), text);
            }
            Err(Error::Denied(c)) => return Err(Error::Denied(c)),
            Err(_) => {}
        }
    }
    Ok(out)
}

/// The directories from `dir` up to `root`, nearest first.
fn ancestors(dir: &str, root: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut dir = dir.to_owned();
    while paths::is_within(&dir, root) || dir == root {
        out.push(dir.clone());
        if dir == root {
            break;
        }
        let parent = paths::parent(&dir).to_owned();
        if parent == dir {
            break;
        }
        dir = parent;
    }
    out
}

/// `PackageVersion`/`GlobalPackageReference` items of `dotnet msbuild <project>
/// -getItem:PackageVersion -getItem:GlobalPackageReference`, per defining file.
pub fn parse_evaluated_central(stdout: &str) -> Vec<(String, CentralVersions)> {
    let Some(json) = stdout.find('{').and_then(|s| stdout.rfind('}').map(|e| &stdout[s..=e])) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let mut out: BTreeMap<String, CentralVersions> = BTreeMap::new();
    for (kind, global) in [("PackageVersion", false), ("GlobalPackageReference", true)] {
        let Some(items) = value["Items"][kind].as_array() else {
            continue;
        };
        for item in items {
            let (Some(id), Some(file)) = (item["Identity"].as_str(), item["DefiningProjectFullPath"].as_str()) else {
                continue;
            };
            let version = item["Version"].as_str().unwrap_or_default().to_owned();
            let entry = out.entry(paths::normalize(file)).or_default();
            let list = if global { &mut entry.global } else { &mut entry.versions };
            list.push((id.to_owned(), version));
        }
    }
    out.into_iter().collect()
}

/// Whether a project asks for a package version its props files don't give.
fn unresolved(p: &DotnetProject) -> bool {
    p.packages.iter().any(|r| r.version.is_empty() && r.origin == Origin::Project)
}

/// Scans `project`. `evaluate` asks MSBuild for the central versions a project
/// sees (`dotnet msbuild -getItem`): the IDE project may be a folder below the
/// one holding `Directory.Packages.props`, which the plugin can't read.
pub fn discover(
    project: &Project,
    evaluate: &mut dyn FnMut(&str) -> Vec<(String, CentralVersions)>,
) -> Result<Solution, Error> {
    let root = paths::normalize(&project.root()?);
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    for glob in ["**/*.csproj", "**/*.fsproj", "**/*.vbproj"] {
        files.extend(read_all(project, glob)?);
    }
    let mut central_text = read_all(project, &format!("**/{CENTRAL}"))?;
    let mut build = read_all(project, &format!("**/{BUILD_PROPS}"))?;
    // The project index need not list props files: look beside and above
    // each project as MSBuild does, once per folder.
    let mut probed: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for path in files.keys() {
        for dir in ancestors(paths::parent(path), &root) {
            if !probed.insert(dir.clone()) {
                continue;
            }
            for (name, found) in [(CENTRAL, &mut central_text), (BUILD_PROPS, &mut build)] {
                let file = paths::join(&dir, name);
                if !found.contains_key(&file)
                    && let Ok(text) = project.read_file(&file)
                {
                    found.insert(file, text);
                }
            }
        }
    }
    let mut central: BTreeMap<String, CentralVersions> =
        central_text.iter().map(|(path, text)| (path.clone(), parse_central(text))).collect();
    let resolve_all = |central: &BTreeMap<String, CentralVersions>| -> Vec<DotnetProject> {
        files.iter().map(|(path, text)| resolve_project(path, text, &root, central, &build)).collect()
    };
    let mut projects = resolve_all(&central);
    // Versions still missing: let MSBuild say which central file applies,
    // once per project that needs it (a few at most).
    let mut asked: Vec<String> = Vec::new();
    for _ in 0..4 {
        let Some(next) = projects
            .iter()
            .find(|p| unresolved(p) && !asked.contains(&p.path))
        else {
            break;
        };
        asked.push(next.path.clone());
        let found = evaluate(&next.path);
        let before = central.len();
        for (file, versions) in found {
            central.entry(file).or_insert(versions);
        }
        if central.len() > before {
            projects = resolve_all(&central);
        }
    }
    projects.sort_by_key(|p| p.relative_path.to_ascii_lowercase());

    let mut solutions: Vec<String> = Vec::new();
    for glob in ["*.sln", "*.slnx"] {
        for file in project.find_files(glob, 20)? {
            let file = paths::normalize(&file);
            if paths::parent(&file) == root {
                solutions.push(file);
            }
        }
    }
    Ok(Solution {
        projects,
        solution_file: (solutions.len() == 1).then(|| solutions.remove(0)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROJECT: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFrameworks>net8.0;net9.0</TargetFrameworks></PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Serilog" />
    <PackageReference Include='Npgsql' Version='8.0.4' />
    <PackageReference Include="Polly">
      <Version>8.4.0</Version>
      <PrivateAssets>all</PrivateAssets>
    </PackageReference>
    <PackageReference Include="Dapper" VersionOverride="2.1.0" />
    <PackageReference Update="Microsoft.SourceLink.GitHub" Version="1.0" />
    <!-- <PackageReference Include="Old" Version="1.0" /> -->
    <PackageReferenceX Include="NotOne" />
  </ItemGroup>
</Project>"#;

    const CENTRAL_PROPS: &str = r#"<Project>
  <PropertyGroup><ManagePackageVersionsCentrally>true</ManagePackageVersionsCentrally></PropertyGroup>
  <ItemGroup>
    <PackageVersion Include="Serilog" Version="4.0.0" />
    <PackageVersion Include="Dapper" Version="2.0.0" />
    <PackageVersion Include="StyleCop.Analyzers" Version="1.1.118" />
    <GlobalPackageReference Include="Nerdbank.GitVersioning" Version="3.6.0" />
  </ItemGroup>
</Project>"#;

    const BUILD: &str = r#"<Project>
  <ItemGroup><PackageReference Include="StyleCop.Analyzers" PrivateAssets="all" /></ItemGroup>
</Project>"#;

    #[test]
    fn reads_package_references_in_every_form() {
        assert_eq!(
            package_references(PROJECT),
            [
                ("Serilog".into(), String::new()),
                ("Npgsql".into(), "8.0.4".into()),
                ("Polly".into(), "8.4.0".into()),
                ("Dapper".into(), "2.1.0".into()),
            ]
        );
        assert_eq!(target_frameworks(PROJECT), ["net8.0", "net9.0"]);
    }

    #[test]
    fn resolves_central_and_inherited_versions() {
        let central = BTreeMap::from([("/repo/Directory.Packages.props".to_owned(), parse_central(CENTRAL_PROPS))]);
        let build = BTreeMap::from([("/repo/src/Directory.Build.props".to_owned(), BUILD.to_owned())]);
        let p = resolve_project("/repo/src/Api/Api.csproj", PROJECT, "/repo", &central, &build);
        assert_eq!(p.name, "Api");
        assert_eq!(p.relative_path, "src/Api/Api.csproj");
        let summary: Vec<(&str, &str, Origin)> =
            p.packages.iter().map(|r| (r.id.as_str(), r.version.as_str(), r.origin)).collect();
        assert_eq!(
            summary,
            [
                ("Dapper", "2.1.0", Origin::Project),
                ("Nerdbank.GitVersioning", "3.6.0", Origin::Inherited),
                ("Npgsql", "8.0.4", Origin::Project),
                ("Polly", "8.4.0", Origin::Project),
                ("Serilog", "4.0.0", Origin::Central),
                ("StyleCop.Analyzers", "1.1.118", Origin::Inherited),
            ]
        );
        assert_eq!(p.package("serilog").unwrap().declared_in, "/repo/Directory.Packages.props");
        assert_eq!(p.package("StyleCop.Analyzers").unwrap().declared_in, "/repo/src/Directory.Build.props");
    }

    #[test]
    fn a_central_file_above_the_ide_root_counts_as_msbuild_finds_it() {
        let central = BTreeMap::from([("/Directory.Packages.props".to_owned(), parse_central(CENTRAL_PROPS))]);
        let p = resolve_project("/repo/Api/Api.csproj", PROJECT, "/repo", &central, &BTreeMap::new());
        assert_eq!(p.package("Serilog").unwrap().version, "4.0.0");
        assert_eq!(p.package("Serilog").unwrap().declared_in, "/Directory.Packages.props");
    }

    #[test]
    fn reads_evaluated_central_versions() {
        let out = r#"{
  "Items": {
    "PackageVersion": [
      { "Identity": "Anatolio.MongoDB", "Version": "1.1.91", "DefiningProjectFullPath": "/Users/me/Mbs/Directory.Packages.props" },
      { "Identity": "Serilog", "Version": "4.0.0", "DefiningProjectFullPath": "/Users/me/Mbs/Directory.Packages.props" }
    ],
    "GlobalPackageReference": [
      { "Identity": "StyleCop.Analyzers", "Version": "1.1.118", "DefiningProjectFullPath": "/Users/me/Mbs/Directory.Packages.props" }
    ]
  }
}"#;
        let found = parse_evaluated_central(out);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "/Users/me/Mbs/Directory.Packages.props");
        assert_eq!(found[0].1.version("anatolio.mongodb"), Some("1.1.91"));
        assert_eq!(found[0].1.global, [("StyleCop.Analyzers".to_owned(), "1.1.118".to_owned())]);
        assert!(parse_evaluated_central("MSBuild version 17.10\nerror MSB1009").is_empty());
    }

    #[test]
    fn xml_entities_and_odd_spacing() {
        let e = elements(r#"<PackageVersion  Include = "A&amp;B"   Version="[1.0,2.0)"/>"#, "packageversion");
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].attr("include"), Some("A&B"));
        assert_eq!(e[0].attr("Version"), Some("[1.0,2.0)"));
        assert!(elements("<PackageVersion", "PackageVersion").is_empty(), "an unfinished tag");
    }

    #[test]
    fn ancestors_stop_at_the_root() {
        assert_eq!(ancestors("/repo/src/Api", "/repo"), ["/repo/src/Api", "/repo/src", "/repo"]);
        assert_eq!(ancestors("/repo", "/repo"), ["/repo"]);
        assert!(ancestors("/elsewhere/Api", "/repo").is_empty());
    }
}
