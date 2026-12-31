//! `hemod-plan`: finds groups of similar compiles, builds a PCH for each, and says in the
//! index which compiles may use it.

pub mod graph;
pub mod headers;
pub mod index;
pub mod json;
pub mod plan;
#[cfg(test)]
mod plan_tests;
pub mod project;
pub mod record;
pub mod scan;
pub mod system;

/// A file that couldn't be read or written, or a program that couldn't be started.
#[derive(Debug, PartialEq)]
pub struct IoError {
    pub path: String,
    pub why: String,
}

impl IoError {
    pub fn new(path: impl Into<String>, why: impl Into<String>) -> IoError {
        IoError { path: path.into(), why: why.into() }
    }
}

/// Adds the name of the file to an error.
pub fn at<T>(path: &str, r: std::io::Result<T>) -> Result<T, IoError> {
    r.map_err(|e| IoError::new(path, crate::sys::describe(&e)))
}

/// The last part of a path. Empty for "/".
pub fn base(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

/// The directory that a file is in.
pub fn parent(path: &str) -> &str {
    match path.trim_end_matches('/').rfind('/') {
        Some(0) => "/",
        Some(n) => path[..n].trim_end_matches('/'),
        None => "",
    }
}

pub fn join(dir: &str, name: &str) -> String {
    if name.starts_with('/') || dir.is_empty() {
        name.to_string()
    } else {
        format!("{}/{name}", dir.trim_end_matches('/'))
    }
}

/// A path without `.` and `..`.
pub fn normalize(path: &str) -> String {
    String::from_utf8_lossy(&crate::reads::normalize(path.as_bytes())).into_owned()
}

/// `path` as seen from `dir`, without `.` and `..`.
pub fn from_dir(dir: &str, path: &str) -> String {
    normalize(&join(dir, path))
}

/// Any bytes as text. Only ASCII matters here.
pub fn text_of(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        for (path, dir, name) in [("/a/b", "/a", "b"), ("/a", "/", "a"), ("a", "", "a"), ("a/", "", "a"), ("/a/b/", "/a", "b"), ("/a//b", "/a", "b")] {
            assert_eq!((parent(path), base(path)), (dir, name), "{path}");
        }
        for (dir, name, both) in [("/a", "b", "/a/b"), ("/a/", "b", "/a/b"), ("", "b", "b"), ("/a", "/b", "/b"), ("/", "b", "/b")] {
            assert_eq!(join(dir, name), both);
        }
        assert_eq!(from_dir("/a/b", "../c/./d"), "/a/c/d");
        assert_eq!(from_dir("/a/b", "/c"), "/c");
    }
}
