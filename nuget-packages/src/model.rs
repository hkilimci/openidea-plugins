//! The domain: the solution's projects and the NuGet packages they reference.
//!
//! - A [`DotnetProject`] is one `.csproj` (or `.fsproj`/`.vbproj`).
//! - A [`PackageRef`] is one package it references, with the version it asks
//!   for: its own `Version`/`VersionOverride`, or the central `PackageVersion`
//!   of `Directory.Packages.props` (Central Package Management).
//! - Packages a project gets from `Directory.Build.props` or a
//!   `GlobalPackageReference` are *inherited*: shown, but changed where they
//!   are declared, not per project.

use serde::Serialize;

use crate::paths;

/// Where a project's reference to a package comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    /// `<PackageReference Include="X" Version="1.0" />` in the project.
    #[default]
    Project,
    /// `<PackageReference Include="X" />` with the version in `Directory.Packages.props`.
    Central,
    /// From `Directory.Build.props` or a `GlobalPackageReference`.
    Inherited,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageRef {
    pub id: String,
    /// The requested version (`1.2.3`, a range such as `[1.0,2.0)`, or a
    /// floating `1.*`); empty when none is found.
    pub version: String,
    pub origin: Origin,
    /// The file that sets the version (the project, `Directory.Packages.props`
    /// or `Directory.Build.props`), absolute.
    pub declared_in: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DotnetProject {
    /// Absolute path of the project file, `/`-separated.
    pub path: String,
    /// The file name without its extension, as Solution Explorer shows it.
    pub name: String,
    /// Path relative to the IDE project root.
    pub relative_path: String,
    pub target_frameworks: Vec<String>,
    /// Sorted by id, without case.
    pub packages: Vec<PackageRef>,
}

impl DotnetProject {
    pub fn directory(&self) -> &str {
        paths::parent(&self.path)
    }

    pub fn package(&self, id: &str) -> Option<&PackageRef> {
        self.packages.iter().find(|p| p.id.eq_ignore_ascii_case(id))
    }
}

/// What discovery found in the IDE project.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Solution {
    pub projects: Vec<DotnetProject>,
    /// The `.sln`/`.slnx` at the root, when there is exactly one: the target
    /// of a solution-wide update check.
    pub solution_file: Option<String>,
}

impl Solution {
    pub fn project(&self, path: &str) -> Option<&DotnetProject> {
        let path = paths::normalize(path);
        self.projects.iter().find(|p| p.path == path)
    }

    /// The project a selected path points at: its project file, its folder, or a file in it.
    pub fn project_at(&self, path: &str) -> Option<&DotnetProject> {
        let path = paths::normalize(path);
        self.project(&path)
            .or_else(|| self.projects.iter().find(|p| p.directory() == path))
            .or_else(|| {
                self.projects
                    .iter()
                    .filter(|p| paths::is_within(&path, p.directory()))
                    .max_by_key(|p| p.directory().len())
            })
    }
}
