//! Finds the solution's projects, DbContexts and migrations from source, the
//! way Rider fills its dialogs: no build, no `dotnet ef dbcontext list`.
//!
//! The parsers are plain functions over text; [`discover`] feeds them from the
//! IDE project (`find_files`, Find in Files, `read_file`).

use std::collections::{BTreeMap, BTreeSet};

use openidea_plugin::host::Project;
use openidea_plugin::{Error, TextQuery};

use crate::model::{DbContextType, DotnetProject, EfPackages, Migration, ProjectKind, Solution};
use crate::paths;

const MAX_PROJECTS: u32 = 2000;
const MAX_MATCHES: u32 = 10_000;
/// Rounds of "classes deriving from a context base we found".
const MAX_DEPTH: usize = 4;

// ---------------------------------------------------------------------------
// .csproj

/// Reads what EF cares about from a project file. MSBuild names are matched
/// without case, as MSBuild does; comments are ignored.
pub fn parse_csproj(path: &str, text: &str, root: &str) -> DotnetProject {
    let path = paths::normalize(path);
    let text = strip_xml_comments(text);
    let dir = paths::parent(&path).to_owned();

    let packages = tag_attribute(&text, "PackageReference", "Include");
    let ef = EfPackages {
        runtime: packages
            .iter()
            .any(|p| p.to_ascii_lowercase().contains("entityframeworkcore")),
        design: packages.iter().any(|p| {
            let p = p.to_ascii_lowercase();
            p == "microsoft.entityframeworkcore.design"
                || p == "microsoft.entityframeworkcore.tools"
        }),
        providers: packages
            .iter()
            .filter(|p| is_provider_package(p))
            .cloned()
            .collect(),
    };

    let lower = text.to_ascii_lowercase();
    let sdk = tag_attribute(&text, "Project", "Sdk")
        .join(";")
        .to_ascii_lowercase()
        + &tag_attribute(&text, "Sdk", "Name")
            .join(";")
            .to_ascii_lowercase();
    let output = element_text(&text, "OutputType")
        .into_iter()
        .map(|t| t.to_ascii_lowercase())
        .collect::<Vec<_>>();
    let executable = sdk.contains("microsoft.net.sdk.web")
        || sdk.contains("microsoft.net.sdk.worker")
        || output.iter().any(|o| o == "exe" || o == "winexe")
        || lower.contains("<azurefunctionsversion");

    let mut target_frameworks: Vec<String> = Vec::new();
    for value in element_text(&text, "TargetFrameworks")
        .into_iter()
        .chain(element_text(&text, "TargetFramework"))
    {
        for tfm in value.split(';').map(str::trim) {
            if !tfm.is_empty() && !tfm.contains("$(") && !target_frameworks.iter().any(|t| t == tfm)
            {
                target_frameworks.push(tfm.to_owned());
            }
        }
    }

    let references = tag_attribute(&text, "ProjectReference", "Include")
        .iter()
        .map(|r| paths::join(&dir, r))
        .collect();

    DotnetProject {
        name: paths::stem(&path).to_owned(),
        relative_path: paths::relative_to(&path, &paths::normalize(root)).to_owned(),
        path,
        kind: if executable {
            ProjectKind::Executable
        } else {
            ProjectKind::Library
        },
        target_frameworks,
        ef,
        references,
        connection_names: Vec::new(),
    }
}

/// The EF Core database providers Scaffold DbContext offers when the
/// solution references none.
pub const KNOWN_PROVIDERS: [&str; 7] = [
    "Microsoft.EntityFrameworkCore.SqlServer",
    "Npgsql.EntityFrameworkCore.PostgreSQL",
    "Oracle.EntityFrameworkCore",
    "Pomelo.EntityFrameworkCore.MySql",
    "MySql.EntityFrameworkCore",
    "Microsoft.EntityFrameworkCore.Sqlite",
    "FirebirdSql.EntityFrameworkCore.Firebird",
];

/// A package that is an EF Core database provider: an `*EntityFrameworkCore*`
/// package that isn't the core library, a tooling package or an add-on.
pub fn is_provider_package(package: &str) -> bool {
    let p = package.to_ascii_lowercase();
    if KNOWN_PROVIDERS.iter().any(|k| k.eq_ignore_ascii_case(&p)) {
        return true;
    }
    const NOT_PROVIDERS: [&str; 12] = [
        "microsoft.entityframeworkcore",
        "microsoft.entityframeworkcore.design",
        "microsoft.entityframeworkcore.tools",
        "microsoft.entityframeworkcore.relational",
        "microsoft.entityframeworkcore.abstractions",
        "microsoft.entityframeworkcore.analyzers",
        "microsoft.entityframeworkcore.proxies",
        "microsoft.entityframeworkcore.inmemory",
        "microsoft.entityframeworkcore.cosmos",
        "microsoft.entityframeworkcore.tasks",
        "microsoft.aspnetcore.identity.entityframeworkcore",
        "microsoft.extensions.diagnostics.healthchecks.entityframeworkcore",
    ];
    p.contains("entityframeworkcore")
        && !NOT_PROVIDERS.contains(&p.as_str())
        && !p.contains(".design")
        && !p.contains("test")
        && !p.ends_with(".nettopologysuite")
        && !p.ends_with(".nodatime")
        && !p.contains("hierarchyid")
}

/// The keys of the `ConnectionStrings` object of an `appsettings*.json`, which
/// may have comments and trailing commas. Only the keys: values stay unread.
pub fn connection_string_names(json: &str) -> Vec<String> {
    let cleaned = strip_json_comments(json);
    let value: serde_json::Value = match serde_json::from_str(&cleaned) {
        Ok(v) => v,
        Err(_) => match serde_json::from_str(&strip_trailing_commas(&cleaned)) {
            Ok(v) => v,
            Err(_) => return Vec::new(),
        },
    };
    value
        .as_object()
        .and_then(|o| {
            o.iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("ConnectionStrings"))
        })
        .and_then(|(_, v)| v.as_object())
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default()
}

/// `//` and `/* */` comments outside strings become spaces.
fn strip_json_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    out
}

/// `,` before `}` or `]` (outside strings) is dropped.
fn strip_trailing_commas(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut escaped = false;
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == '"' {
            in_string = true;
        }
        if c == ',' {
            let next = chars[i + 1..].iter().find(|c| !c.is_whitespace());
            if matches!(next, Some('}') | Some(']')) {
                continue;
            }
        }
        out.push(c);
    }
    out
}

fn strip_xml_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        rest = match rest[start..].find("-->") {
            Some(end) => &rest[start + end + 3..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// Start offsets of `<name` tags (followed by a space, `/` or `>`).
fn tag_starts(text: &str, name: &str) -> Vec<usize> {
    let lower = text.to_ascii_lowercase();
    let needle = format!("<{}", name.to_ascii_lowercase());
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = lower[from..].find(&needle) {
        let at = from + i;
        let next = lower.as_bytes().get(at + needle.len()).copied();
        if matches!(next, Some(b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'>')) {
            out.push(at);
        }
        from = at + needle.len();
    }
    out
}

/// The values of `attr` on every `<name …>` tag.
fn tag_attribute(text: &str, name: &str, attr: &str) -> Vec<String> {
    let mut out = Vec::new();
    for start in tag_starts(text, name) {
        let end = text[start..].find('>').map_or(text.len(), |e| start + e);
        let tag = &text[start..end];
        if let Some(value) = attribute(tag, attr) {
            out.push(value);
        }
    }
    out
}

fn attribute(tag: &str, attr: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = attr.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(&needle) {
        let at = from + i;
        from = at + needle.len();
        let before = lower[..at].chars().next_back();
        if !before.is_some_and(char::is_whitespace) {
            continue;
        }
        let rest = tag[at + needle.len()..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        let quote = rest.chars().next()?;
        if quote != '"' && quote != '\'' {
            continue;
        }
        let value = &rest[1..];
        return value.find(quote).map(|e| value[..e].trim().to_owned());
    }
    None
}

/// The text of every `<name>…</name>` element.
fn element_text(text: &str, name: &str) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    let close = format!("</{}>", name.to_ascii_lowercase());
    let mut out = Vec::new();
    for start in tag_starts(text, name) {
        let Some(open_end) = text[start..].find('>').map(|e| start + e) else {
            continue;
        };
        if text[..open_end].ends_with('/') {
            continue;
        }
        if let Some(e) = lower[open_end..].find(&close) {
            out.push(text[open_end + 1..open_end + e].trim().to_owned());
        }
    }
    out
}

// ---------------------------------------------------------------------------
// C#

/// A `class` declaration line: its name, the simple name of its first base
/// type, and whether it is abstract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassDeclaration {
    pub name: String,
    pub base: Option<String>,
    pub is_abstract: bool,
}

/// Parses one source line such as
/// `public sealed class AppDb(DbContextOptions<AppDb> o) : IdentityDbContext<User>(o), IFoo`.
pub fn parse_class_declaration(line: &str) -> Option<ClassDeclaration> {
    let trimmed = line.trim_start();
    if trimmed.starts_with("//") || trimmed.starts_with('*') || trimmed.starts_with("/*") {
        return None;
    }
    let code = match trimmed.find("//") {
        Some(i) => &trimmed[..i],
        None => trimmed,
    };
    let at = find_keyword(code, "class")?;
    let is_abstract = code[..at].split_whitespace().any(|w| w == "abstract");
    let mut rest = code[at + "class".len()..].trim_start();

    let name_len = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '@'))
        .unwrap_or(rest.len());
    if name_len == 0 {
        return None;
    }
    let name = rest[..name_len].trim_start_matches('@').to_owned();
    rest = rest[name_len..].trim_start();
    if rest.starts_with('<') {
        rest = skip_balanced(rest, '<', '>')?.trim_start();
    }
    if rest.starts_with('(') {
        rest = skip_balanced(rest, '(', ')')?.trim_start();
    }
    let base = rest
        .strip_prefix(':')
        .and_then(|b| simple_type_name(b.trim_start()));
    Some(ClassDeclaration {
        name,
        base,
        is_abstract,
    })
}

/// The start of `word` as a whole word in `code`.
fn find_keyword(code: &str, word: &str) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut from = 0;
    while let Some(i) = code[from..].find(word) {
        let at = from + i;
        let before_ok = at == 0 || bytes[at - 1].is_ascii_whitespace();
        let after_ok = bytes
            .get(at + word.len())
            .is_some_and(u8::is_ascii_whitespace);
        if before_ok && after_ok {
            return Some(at);
        }
        from = at + word.len();
    }
    None
}

/// Skips `open … close` (nested) at the start of `s`.
fn skip_balanced(s: &str, open: char, close: char) -> Option<&str> {
    let mut depth = 0usize;
    for (i, c) in s.char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(&s[i + c.len_utf8()..]);
            }
        }
    }
    None
}

/// `global::Microsoft.AspNetCore.Identity.IdentityDbContext<User, Role>(o), I` → `IdentityDbContext`.
fn simple_type_name(s: &str) -> Option<String> {
    let s = s.trim_start_matches("global::");
    let end = s
        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.' || c == '@'))
        .unwrap_or(s.len());
    let qualified = &s[..end];
    let name = qualified.rsplit('.').next()?.trim_start_matches('@');
    (!name.is_empty()).then(|| name.to_owned())
}

/// Whether a base type name is one of EF Core's context types.
///
/// Bases in packages can't be followed through the sources, so a name that
/// ends with `DbContext`, or with `DbContextBase` (`AnatolioDbContextBase`),
/// counts as one.
pub fn is_ef_context_base(name: &str) -> bool {
    let name = name.strip_suffix("Base").unwrap_or(name);
    name.ends_with("DbContext") || name == "IdentityUserContext"
}

/// `namespace Mbs.Data;` or `namespace Mbs.Data {`: the first one in the file.
pub fn parse_namespace(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix("namespace")?;
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let rest = rest.trim_start();
        let end = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
            .unwrap_or(rest.len());
        (end > 0).then(|| rest[..end].to_owned())
    })
}

/// `[Migration("20240115093000_AddTransformers")]` → the id.
pub fn parse_migration_attribute(line: &str) -> Option<String> {
    let at = line.find("Migration(\"")?;
    let before = line[..at].chars().next_back();
    if !matches!(before, Some('[' | '.' | ',' | ' ')) {
        return None;
    }
    let rest = &line[at + "Migration(\"".len()..];
    let id = &rest[..rest.find('"')?];
    (!id.is_empty()).then(|| id.to_owned())
}

/// `[DbContext(typeof(Mbs.Data.MbsDbContext))]` → `Mbs.Data.MbsDbContext`.
pub fn parse_dbcontext_attribute(line: &str) -> Option<String> {
    let at = line.find("DbContext(typeof(")?;
    let rest = &line[at + "DbContext(typeof(".len()..];
    let name = rest[..rest.find(')')?].trim();
    (!name.is_empty()).then(|| name.to_owned())
}

// ---------------------------------------------------------------------------
// From the IDE project

fn cs_query(pattern: &str) -> TextQuery {
    TextQuery {
        pattern: pattern.to_owned(),
        regex: true,
        case_sensitive: true,
        whole_word: false,
        include: vec!["*.cs".into(), "**/*.cs".into()],
        exclude: vec!["**/bin/**".into(), "**/obj/**".into()],
    }
}

/// Scans `project`; `progress` is called between steps (it renews the task's budget).
pub fn discover(project: &Project, progress: &dyn Fn(&str)) -> Result<Solution, Error> {
    let root = project.root()?;
    progress("Reading project files");
    let mut projects = Vec::new();
    for file in project.find_files("**/*.csproj", MAX_PROJECTS)? {
        let normalized = paths::normalize(&file);
        if normalized.contains("/bin/") || normalized.contains("/obj/") {
            continue;
        }
        match project.read_file(&file) {
            Ok(text) => projects.push(parse_csproj(&file, &text, &root)),
            Err(Error::Denied(c)) => return Err(Error::Denied(c)),
            Err(_) => continue,
        }
    }
    projects.sort_by_key(|a| a.relative_path.to_ascii_lowercase());
    let mut solution = Solution {
        projects,
        ..Solution::default()
    };

    progress("Reading connection string names");
    let mut names: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for file in project.find_files("**/appsettings*.json", MAX_PROJECTS)? {
        let normalized = paths::normalize(&file);
        if normalized.contains("/bin/") || normalized.contains("/obj/") {
            continue;
        }
        let Some(owner) = solution.project_of(&normalized) else {
            continue;
        };
        if paths::parent(&normalized) != owner.directory() {
            continue;
        }
        let owner = owner.path.clone();
        if let Ok(text) = project.read_file(&file) {
            names
                .entry(owner)
                .or_default()
                .extend(connection_string_names(&text));
        }
    }
    for p in &mut solution.projects {
        if let Some(found) = names.remove(&p.path) {
            p.connection_names = found.into_iter().collect();
        }
    }

    progress("Looking for DbContext classes");
    solution.contexts = find_contexts(project, &solution, progress)?;

    progress("Looking for migrations");
    solution.migrations = find_migrations(project, &solution)?;
    Ok(solution)
}

fn find_contexts(
    project: &Project,
    solution: &Solution,
    progress: &dyn Fn(&str),
) -> Result<Vec<DbContextType>, Error> {
    // (file, declaration) of every class deriving, directly or not, from a context type.
    let mut found: Vec<(String, ClassDeclaration)> = Vec::new();
    let mut known: BTreeSet<String> = BTreeSet::new();

    let mut files = FileCache::default();

    let first = search_declarations(
        project,
        &mut files,
        r"\bclass\s+\w+.*(DbContext|IdentityUserContext)",
        r"\w*(DbContext|IdentityUserContext)",
    )?;
    for (file, decl) in first {
        if decl.base.as_deref().is_some_and(is_ef_context_base) && known.insert(decl.name.clone()) {
            found.push((file, decl));
        }
    }

    // `class MbsDbContext : MbsContextBase` where the base itself derives from DbContext.
    let mut frontier: Vec<String> = known.iter().cloned().collect();
    for _ in 0..MAX_DEPTH {
        if frontier.is_empty() {
            break;
        }
        progress("Looking for DbContext classes");
        let names = frontier.join("|");
        let derived = search_declarations(
            project,
            &mut files,
            &format!(r"\bclass\s+\w+.*:\s*(global::)?([\w.]+\.)?({names})\b"),
            &format!(r"({names})\b"),
        )?;
        frontier.clear();
        for (file, decl) in derived {
            let derives = decl.base.as_ref().is_some_and(|b| known.contains(b));
            if derives && known.insert(decl.name.clone()) {
                frontier.push(decl.name.clone());
                found.push((file, decl));
            }
        }
    }

    let mut namespaces: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut contexts = Vec::new();
    for (file, decl) in found {
        if decl.is_abstract {
            continue;
        }
        let Some(owner) = solution.project_of(&file) else {
            continue;
        };
        let ns = namespaces
            .entry(file.clone())
            .or_insert_with(|| files.read(project, &file).and_then(parse_namespace))
            .clone();
        contexts.push(DbContextType {
            full_name: ns.map_or_else(|| decl.name.clone(), |ns| format!("{ns}.{}", decl.name)),
            name: decl.name,
            project: owner.path.clone(),
            file,
        });
    }
    contexts.sort_by(|a, b| a.full_name.cmp(&b.full_name));
    contexts.dedup_by(|a, b| a.full_name == b.full_name);
    Ok(contexts)
}

/// Source files read once per scan.
#[derive(Default)]
struct FileCache(BTreeMap<String, Option<String>>);

impl FileCache {
    fn read(&mut self, project: &Project, path: &str) -> Option<&str> {
        self.0
            .entry(path.to_owned())
            .or_insert_with(|| project.read_file(path).ok())
            .as_deref()
    }
}

/// The class declarations whose base list matches: on the `class` line
/// (`one_line`, a whole-line pattern), or on a later line of a declaration
/// that spans several (`continued_base`, the base type after `:`), as with
/// a primary constructor whose parameters take a line each.
fn search_declarations(
    project: &Project,
    files: &mut FileCache,
    one_line: &str,
    continued_base: &str,
) -> Result<Vec<(String, ClassDeclaration)>, Error> {
    let continued = format!(r"(^\s*|\)\s*):\s*(global::)?([\w.]+\.)?{continued_base}");
    let mut out: Vec<(String, ClassDeclaration)> = Vec::new();
    for pattern in [one_line, continued.as_str()] {
        for m in project.search_text(&cs_query(pattern), MAX_MATCHES)?.matches {
            let complete = parse_class_declaration(&m.line).filter(|d| d.base.is_some());
            let decl = match complete {
                Some(d) => Some(d),
                None => files
                    .read(project, &m.location.path)
                    .and_then(|text| declaration_around(text, m.location.range.start.line as usize)),
            };
            if let Some(decl) = decl
                && !out.iter().any(|(f, d)| *f == m.location.path && d.name == decl.name)
            {
                out.push((m.location.path.clone(), decl));
            }
        }
    }
    Ok(out)
}

/// How far a declaration may spread over lines (attributes aside).
const MAX_DECLARATION_LINES: usize = 40;

/// The class declaration that contains line `line` (0-based) of `text`: the
/// nearest `class` line at or above it, joined up to its body. `None` when
/// that declaration ends before `line`.
pub fn declaration_around(text: &str, line: usize) -> Option<ClassDeclaration> {
    let lines: Vec<&str> = text.lines().collect();
    let line = line.min(lines.len().checked_sub(1)?);
    let code = |l: &str| -> String {
        let t = l.trim_start();
        if t.starts_with("//") || t.starts_with("/*") || t.starts_with('*') {
            return String::new();
        }
        t.find("//").map_or(t, |i| &t[..i]).to_owned()
    };
    let start = (line.saturating_sub(MAX_DECLARATION_LINES)..=line)
        .rev()
        .find(|&i| find_keyword(&code(lines[i]), "class").is_some())?;
    let mut joined = String::new();
    let mut depth = 0i32;
    for (i, l) in lines.iter().enumerate().skip(start).take(MAX_DECLARATION_LINES) {
        for c in code(l).chars() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                '{' | ';' if depth <= 0 => {
                    return (i >= line).then(|| parse_class_declaration(&joined)).flatten();
                }
                _ => {}
            }
            joined.push(c);
        }
        joined.push(' ');
    }
    None
}

fn find_migrations(project: &Project, solution: &Solution) -> Result<Vec<Migration>, Error> {
    let ids = project.search_text(&cs_query(r#"Migration\(""#), MAX_MATCHES)?;
    let contexts = project.search_text(&cs_query(r"DbContext\(typeof\("), MAX_MATCHES)?;
    let context_of: BTreeMap<String, String> = contexts
        .matches
        .iter()
        .filter_map(|m| Some((m.location.path.clone(), parse_dbcontext_attribute(&m.line)?)))
        .collect();

    let mut migrations: Vec<Migration> = ids
        .matches
        .iter()
        .filter_map(|m| {
            let id = parse_migration_attribute(&m.line)?;
            let owner = solution.project_of(&m.location.path)?;
            Some(Migration::from_id(
                &id,
                context_of.get(&m.location.path).cloned(),
                owner.path.clone(),
                m.location.path.clone(),
            ))
        })
        .collect();
    migrations.sort_by(|a, b| a.id.cmp(&b.id).then_with(|| a.project.cmp(&b.project)));
    migrations.dedup_by(|a, b| a.id == b.id && a.project == b.project);
    Ok(migrations)
}

#[cfg(test)]
mod tests {
    use super::*;

    const API: &str = r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup>
    <TargetFramework>net8.0</TargetFramework>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Microsoft.EntityFrameworkCore.Design" Version="8.0.4">
      <PrivateAssets>all</PrivateAssets>
    </PackageReference>
    <!-- <PackageReference Include="Old.Package" /> -->
  </ItemGroup>
  <ItemGroup>
    <ProjectReference Include="..\Mbs.Data\Mbs.Data.csproj" />
  </ItemGroup>
</Project>"#;

    const DATA: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFrameworks>net8.0;net9.0</TargetFrameworks></PropertyGroup>
  <ItemGroup>
    <PackageReference Include='Oracle.EntityFrameworkCore' Version='8.23.40' />
    <packagereference include="Npgsql.EntityFrameworkCore.PostgreSQL" />
  </ItemGroup>
</Project>"#;

    #[test]
    fn reads_an_aspnet_startup_project() {
        let p = parse_csproj("/repo/src/Mbs.Api/Mbs.Api.csproj", API, "/repo");
        assert_eq!(p.name, "Mbs.Api");
        assert_eq!(p.relative_path, "src/Mbs.Api/Mbs.Api.csproj");
        assert_eq!(p.kind, ProjectKind::Executable);
        assert_eq!(p.target_frameworks, ["net8.0"]);
        assert_eq!(
            p.ef,
            EfPackages {
                runtime: true,
                design: true,
                providers: vec![],
            }
        );
        assert_eq!(p.references, ["/repo/src/Mbs.Data/Mbs.Data.csproj"]);
    }

    #[test]
    fn reads_a_multi_targeted_library() {
        let p = parse_csproj(r"C:\repo\src\Mbs.Data\Mbs.Data.csproj", DATA, r"C:\repo");
        assert_eq!(p.path, "C:/repo/src/Mbs.Data/Mbs.Data.csproj");
        assert_eq!(p.kind, ProjectKind::Library);
        assert_eq!(p.target_frameworks, ["net8.0", "net9.0"]);
        assert_eq!(
            p.ef,
            EfPackages {
                runtime: true,
                design: false,
                providers: vec![
                    "Oracle.EntityFrameworkCore".into(),
                    "Npgsql.EntityFrameworkCore.PostgreSQL".into()
                ],
            }
        );
        assert!(p.references.is_empty());
    }

    #[test]
    fn console_and_worker_projects_are_executables() {
        let exe = "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup></Project>";
        let worker = "<Project Sdk=\"Microsoft.NET.Sdk.Worker\"></Project>";
        let lib = "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><OutputType>Library</OutputType></PropertyGroup></Project>";
        assert_eq!(
            parse_csproj("/r/a.csproj", exe, "/r").kind,
            ProjectKind::Executable
        );
        assert_eq!(
            parse_csproj("/r/b.csproj", worker, "/r").kind,
            ProjectKind::Executable
        );
        assert_eq!(
            parse_csproj("/r/c.csproj", lib, "/r").kind,
            ProjectKind::Library
        );
    }

    #[test]
    fn parses_context_declarations() {
        let d = |l: &str| parse_class_declaration(l);
        assert_eq!(
            d("public class MbsDbContext : DbContext"),
            Some(ClassDeclaration {
                name: "MbsDbContext".into(),
                base: Some("DbContext".into()),
                is_abstract: false
            })
        );
        assert_eq!(
            d("public sealed class AppDb(DbContextOptions<AppDb> options) : IdentityDbContext<User, Role, Guid>(options), IAppDb")
                .unwrap()
                .base
                .as_deref(),
            Some("IdentityDbContext")
        );
        assert_eq!(
            d("internal partial class Audit : global::Microsoft.EntityFrameworkCore.DbContext {")
                .unwrap()
                .base
                .as_deref(),
            Some("DbContext")
        );
        assert!(
            d("public abstract class MbsContextBase<T> : DbContext where T : class")
                .unwrap()
                .is_abstract
        );
        assert_eq!(
            d("public class Factory : IDesignTimeDbContextFactory<MbsDbContext>")
                .unwrap()
                .base
                .as_deref(),
            Some("IDesignTimeDbContextFactory")
        );
        assert_eq!(d("// public class Old : DbContext"), None);
        assert_eq!(d("var classes = new DbContext();"), None);
        assert_eq!(d("public class Plain").unwrap().base, None);
    }

    #[test]
    fn only_context_bases_count() {
        assert!(is_ef_context_base("DbContext"));
        assert!(is_ef_context_base("IdentityDbContext"));
        assert!(is_ef_context_base("IdentityUserContext"));
        assert!(!is_ef_context_base("IDesignTimeDbContextFactory"));
        assert!(!is_ef_context_base("ModelSnapshot"));
    }

    #[test]
    fn reads_namespaces_and_attributes() {
        assert_eq!(
            parse_namespace("using X;\n\nnamespace Mbs.Data;\n"),
            Some("Mbs.Data".into())
        );
        assert_eq!(
            parse_namespace("namespace Mbs.Data.Context\n{\n"),
            Some("Mbs.Data.Context".into())
        );
        assert_eq!(parse_namespace("// namespaces\nclass X {}"), None);
        assert_eq!(
            parse_migration_attribute(r#"    [Migration("20240115093000_AddTransformers")]"#),
            Some("20240115093000_AddTransformers".into())
        );
        assert_eq!(
            parse_migration_attribute(r#"[DbContext(typeof(A)), Migration("1_X")]"#),
            Some("1_X".into())
        );
        assert_eq!(
            parse_migration_attribute(r#"var m = CreateMigration("x");"#),
            None
        );
        assert_eq!(
            parse_dbcontext_attribute("    [DbContext(typeof(Mbs.Data.MbsDbContext))]"),
            Some("Mbs.Data.MbsDbContext".into())
        );
    }

    #[test]
    fn providers_are_the_database_packages_only() {
        for yes in [
            "Microsoft.EntityFrameworkCore.SqlServer",
            "Oracle.EntityFrameworkCore",
            "Npgsql.EntityFrameworkCore.PostgreSQL",
            "Devart.Data.Oracle.EFCore.EntityFrameworkCore",
        ] {
            assert!(is_provider_package(yes), "{yes}");
        }
        for no in [
            "Microsoft.EntityFrameworkCore",
            "Microsoft.EntityFrameworkCore.Design",
            "Microsoft.EntityFrameworkCore.Relational",
            "Microsoft.EntityFrameworkCore.InMemory",
            "Npgsql.EntityFrameworkCore.PostgreSQL.NodaTime",
            "Microsoft.AspNetCore.Identity.EntityFrameworkCore",
            "Serilog",
        ] {
            assert!(!is_provider_package(no), "{no}");
        }
    }

    #[test]
    fn reads_only_the_names_of_connection_strings() {
        let json = r#"{
  // Local development
  "Logging": { "LogLevel": { "Default": "Information" } },
  "ConnectionStrings": {
    "Default": "Host=localhost;Password=pa//ss", /* main */
    "Legacy": "Data Source=old",
  },
}"#;
        assert_eq!(connection_string_names(json), ["Default", "Legacy"]);
        assert!(connection_string_names("{}").is_empty());
        assert!(connection_string_names("not json").is_empty());
    }

    #[test]
    fn context_bases_from_packages_count_by_name() {
        assert!(is_ef_context_base("DbContext"));
        assert!(is_ef_context_base("AnatolioDbContext"));
        assert!(is_ef_context_base("AnatolioDbContextBase"));
        assert!(!is_ef_context_base("IDesignTimeDbContextFactory"));
        assert!(!is_ef_context_base("DbContextOptions"));
    }

    /// Mbs's `ApplicationDbContext`: a primary constructor over several lines.
    const MULTI_LINE: &str = "namespace Mbs.Infrastructure.Data;

[SuppressMessage(\"x\", \"y\")]
public class ApplicationDbContext(
    DbContextOptions<ApplicationDbContext> options,
    IOptions<AnatolioDbContextOptions> anatolioOptions, // tenant options
    IUserContext<long> mbsUserContext)
    : AnatolioDbContext(options, anatolioOptions, mbsUserContext)
{
    public DbSet<Account> Accounts { get; set; }
}

public class Other : Something
{
}
";

    #[test]
    fn follows_declarations_over_several_lines() {
        let expected = Some(ClassDeclaration {
            name: "ApplicationDbContext".into(),
            base: Some("AnatolioDbContext".into()),
            is_abstract: false,
        });
        // From the `class` line (Find in Files matched the name) and from the base line.
        assert_eq!(declaration_around(MULTI_LINE, 3), expected);
        assert_eq!(declaration_around(MULTI_LINE, 7), expected);
        assert_eq!(
            parse_class_declaration("public class ApplicationDbContext("),
            None,
            "the line alone is not enough"
        );
        // A line after the declaration's body began isn't part of it.
        assert_eq!(declaration_around(MULTI_LINE, 9), None);
        assert_eq!(
            declaration_around(MULTI_LINE, 12).and_then(|d| d.base),
            Some("Something".into())
        );
        let closing = "public sealed class AuditDb(\n    DbContextOptions o) : DbContext(o)\n{\n}";
        assert_eq!(
            declaration_around(closing, 1).map(|d| (d.name, d.base)),
            Some(("AuditDb".into(), Some("DbContext".into())))
        );
    }
}
