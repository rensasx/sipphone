//! The Rust files of a crate, and which part of them is the application and which is its tests.

use std::fs;
use std::path::{Path, PathBuf};

/// A Rust file: its path inside the crate and what it holds.
pub struct Source {
    pub path: PathBuf,
    pub text: String,
}

/// The folder of the crate whose rules are checked.
pub struct CrateDir(PathBuf);

impl CrateDir {
    /// `manifest_dir`: `env!("CARGO_MANIFEST_DIR")` of the crate.
    pub fn new(manifest_dir: &str) -> Self {
        Self(PathBuf::from(manifest_dir))
    }

    /// Where `inside`, a path inside the crate, is on the disk.
    pub fn path(&self, inside: impl AsRef<Path>) -> PathBuf {
        self.0.join(inside)
    }

    pub fn read(&self, file: &str) -> String {
        let path = self.path(file);
        fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
    }

    /// Every Rust file below `dir`, the tests too.
    pub fn rust_files(&self, dir: &str) -> Vec<Source> {
        let mut files = Vec::new();
        self.collect(&self.path(dir), &mut files);
        assert!(!files.is_empty(), "{dir} holds no Rust files");
        files
    }

    /// What `dir`, `src` or a folder in it, adds to the application: the files without their tests.
    pub fn production(&self, dir: &str) -> Vec<Source> {
        let mut files = without_tests(self.rust_files("src"));
        files.retain(|file| file.path.starts_with(dir));
        assert!(!files.is_empty(), "{dir} holds no code of the application");
        files
    }

    fn collect(&self, dir: &Path, files: &mut Vec<Source>) {
        for entry in fs::read_dir(dir).expect("readable directory") {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                self.collect(&path, files);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = fs::read_to_string(&path).expect("readable source");
                let path = path.strip_prefix(&self.0).expect("a file of the crate");
                files.push(Source {
                    path: path.to_owned(),
                    text,
                });
            }
        }
    }
}

/// `files` without the modules under `#[cfg(test)]`: a module in its own file goes with its folder, one
/// inside another file leaves empty lines, so the line numbers stay.
fn without_tests(mut files: Vec<Source>) -> Vec<Source> {
    let mut test_modules = Vec::new();
    for file in &mut files {
        let (code, names) = cut_tests(&file.text);
        file.text = code;
        let folder = module_folder(&file.path);
        test_modules.extend(names.iter().map(|name| folder.join(name)));
    }
    files.retain(|file| {
        !test_modules
            .iter()
            .any(|module| file.path.starts_with(module) || file.path == module.with_extension("rs"))
    });
    files
}

/// Where the modules declared in the file `path` stand.
fn module_folder(path: &Path) -> PathBuf {
    let holds_modules = ["lib.rs", "main.rs", "mod.rs"].map(|name| path.ends_with(name));
    if holds_modules.contains(&true) {
        path.with_file_name("")
    } else {
        path.with_extension("")
    }
}

/// `text` without the bodies of its test modules, and the names of those in files of their own. Relies on
/// `rustfmt`: a module of the file starts and ends at the start of a line.
fn cut_tests(text: &str) -> (String, Vec<String>) {
    let lines: Vec<&str> = text.lines().collect();
    let mut code = String::new();
    let mut names = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let attributes = lines[at..].iter().take_while(|line| line.starts_with("#["));
        let item = at + attributes.count();
        let module = lines.get(item).and_then(|line| module_name(line));
        let module = module.filter(|_| lines[at..item].contains(&"#[cfg(test)]"));
        let end = match module {
            Some(name) if name.ends_with(';') => {
                names.push(name.trim_end_matches(';').to_owned());
                item + 1
            }
            Some(_) => {
                let body = lines[item..].iter().take_while(|line| **line != "}");
                item + body.count() + 1
            }
            None => {
                let end = lines.len().min(item + 1);
                for line in &lines[at..end] {
                    code.push_str(line);
                    code.push('\n');
                }
                at = end;
                continue;
            }
        };
        code.extend((at..end).map(|_| '\n'));
        at = end;
    }
    (code, names)
}

/// `NAME;` or `NAME {` of a line that declares a module.
fn module_name(line: &str) -> Option<&str> {
    let (visibility, name) = line.split_once("mod ")?;
    (visibility.is_empty() || visibility.starts_with("pub")).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::{Source, without_tests};

    fn left_of(files: &[(&str, &str)]) -> Vec<(String, String)> {
        let files = files.iter().map(|(path, text)| Source {
            path: path.into(),
            text: (*text).to_owned(),
        });
        let left = without_tests(files.collect()).into_iter();
        left.map(|file| (file.path.display().to_string(), file.text))
            .collect()
    }

    fn paths_left(files: &[(&str, &str)]) -> Vec<String> {
        left_of(files).into_iter().map(|(path, _)| path).collect()
    }

    #[test]
    fn a_test_module_goes_with_its_folder() {
        let files = [
            ("src/lib.rs", "mod a;\nmod b;\n"),
            ("src/a.rs", "#[cfg(test)]\nmod tests;\n"),
            ("src/a/tests.rs", ""),
            (
                "src/b/mod.rs",
                "#[cfg(test)]\n#[cfg(unix)]\npub(crate) mod fake;\nmod tests;\n",
            ),
            ("src/b/fake/mod.rs", ""),
            ("src/b/fake/deep.rs", ""),
            ("src/b/tests.rs", ""),
            ("src/tests.rs", ""),
        ];
        let left = [
            "src/lib.rs",
            "src/a.rs",
            "src/b/mod.rs",
            "src/b/tests.rs",
            "src/tests.rs",
        ];
        assert_eq!(paths_left(&files), left);
    }

    #[test]
    fn a_test_module_inside_a_file_leaves_empty_lines() {
        let text = "fn a() {}\n\n#[cfg(test)]\nmod tests {\n    fn b() {\n    }\n}\nfn c() {}\n";
        let left = left_of(&[("src/a.rs", text)]);
        assert_eq!(left[0].1, "fn a() {}\n\n\n\n\n\n\nfn c() {}\n");
    }

    #[test]
    fn other_code_for_tests_stays() {
        let text = "#[cfg(test)]\nuse std::fs;\n#[derive(Debug)]\nstruct A {\n    #[cfg(test)]\n    b: u8,\n}\nmod c {\n}\n#[cfg(unix)]\nmod d {\n}\n";
        assert_eq!(left_of(&[("src/a.rs", text)])[0].1, text);
    }
}
