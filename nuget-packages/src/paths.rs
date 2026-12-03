//! Path text helpers. The IDE may hand us `C:\…` or `/…` paths and MSBuild
//! writes `..\Core\Core.csproj`, so paths are compared in one form: `/`
//! separators, `.` and `..` resolved. `dotnet` accepts that form on Windows too.

/// `/`-separated with `.` and `..` resolved; a trailing `/` is dropped.
pub fn normalize(path: &str) -> String {
    let path = path.replace('\\', "/");
    let (prefix, rest) = split_root(&path);
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else if prefix.is_empty() {
                    parts.push("..");
                }
            }
            p => parts.push(p),
        }
    }
    format!("{prefix}{}", parts.join("/"))
}

/// The root part (`/`, `C:/`, `//server/`) and the rest.
fn split_root(path: &str) -> (&str, &str) {
    let b = path.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        let end = if b.get(2) == Some(&b'/') { 3 } else { 2 };
        return path.split_at(end);
    }
    if path.starts_with("//") {
        return path.split_at(2);
    }
    if path.starts_with('/') {
        return path.split_at(1);
    }
    ("", path)
}

/// Joins a relative path onto a directory; an absolute `rel` wins.
pub fn join(dir: &str, rel: &str) -> String {
    let rel_n = rel.replace('\\', "/");
    if !split_root(&rel_n).0.is_empty() {
        return normalize(&rel_n);
    }
    let sep = if dir.ends_with('/') { "" } else { "/" };
    normalize(&format!("{dir}{sep}{rel_n}"))
}

/// Everything before the last `/` (of a normalized path).
pub fn parent(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) => "/",
        Some(i) => &path[..i],
        None => "",
    }
}

/// The file name without its extension.
pub fn stem(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.rfind('.') {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    }
}

/// Whether `path` is inside `dir` (both normalized).
pub fn is_within(path: &str, dir: &str) -> bool {
    let dir = dir.trim_end_matches('/');
    path.len() > dir.len() && path.starts_with(dir) && path.as_bytes()[dir.len()] == b'/'
}

/// `path` relative to `root` when inside it, else `path` itself.
pub fn relative_to<'a>(path: &'a str, root: &str) -> &'a str {
    let root = root.trim_end_matches('/');
    if is_within(path, root) {
        &path[root.len() + 1..]
    } else {
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_both_separators_and_dot_segments() {
        assert_eq!(
            normalize("/repo/src/Api/../Data/./Data.csproj"),
            "/repo/src/Data/Data.csproj"
        );
        assert_eq!(
            normalize(r"C:\work\Mbs\src\..\Mbs.Data\Mbs.Data.csproj"),
            "C:/work/Mbs/Mbs.Data/Mbs.Data.csproj"
        );
        assert_eq!(normalize("/repo/"), "/repo");
        assert_eq!(normalize("/../x"), "/x");
        assert_eq!(normalize("../x"), "../x");
    }

    #[test]
    fn joins_msbuild_style_references() {
        assert_eq!(
            join("/repo/src/Api", r"..\Data\Data.csproj"),
            "/repo/src/Data/Data.csproj"
        );
        assert_eq!(join("/repo/src/Api", "/abs/X.csproj"), "/abs/X.csproj");
        assert_eq!(join("C:/w/Api", r"D:\lib\Lib.csproj"), "D:/lib/Lib.csproj");
    }

    #[test]
    fn splits_names() {
        assert_eq!(parent("/repo/src/Data/Data.csproj"), "/repo/src/Data");
        assert_eq!(parent("/Data.csproj"), "/");
        assert_eq!(stem("/repo/src/Mbs.Data/Mbs.Data.csproj"), "Mbs.Data");
        assert_eq!(stem(r"C:\x\Api.csproj"), "Api");
    }

    #[test]
    fn containment_needs_a_separator() {
        assert!(is_within("/repo/src/Data/X.cs", "/repo/src/Data"));
        assert!(!is_within("/repo/src/DataX/X.cs", "/repo/src/Data"));
        assert!(!is_within("/repo/src/Data", "/repo/src/Data"));
        assert_eq!(
            relative_to("/repo/src/Data/Data.csproj", "/repo/"),
            "src/Data/Data.csproj"
        );
        assert_eq!(
            relative_to("/elsewhere/X.csproj", "/repo"),
            "/elsewhere/X.csproj"
        );
    }
}
