//! Host archive command plans. CPT owns verification, entry checks and execution.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchiveDriver {
    pub program: String,
    pub list: Vec<String>,
    pub extract: Vec<String>,
}

impl ArchiveDriver {
    pub fn validate(&self) -> Result<(), String> {
        if self.program.trim().is_empty()
            || !self.list.iter().any(|arg| arg == "{archive}")
            || !self.extract.iter().any(|arg| arg == "{archive}")
            || !self.extract.iter().any(|arg| arg == "{directory}")
        {
            return Err("archive_driver needs a program, {archive} in list and extract, and {directory} in extract".into());
        }
        Ok(())
    }

    fn argv(&self, template: &[String], archive: &str, directory: &str) -> Vec<String> {
        std::iter::once(self.program.clone())
            .chain(template.iter().map(|arg| match arg.as_str() {
                "{archive}" => archive.to_owned(),
                "{directory}" => directory.to_owned(),
                _ => arg.clone(),
            }))
            .collect()
    }

    pub fn list(&self, archive: &str) -> Vec<String> {
        self.argv(&self.list, archive, "")
    }

    pub fn extract(&self, archive: &str, directory: &str) -> Vec<String> {
        self.argv(&self.extract, archive, directory)
    }
}

fn driver(program: &str, list: &[&str], extract: &[&str]) -> ArchiveDriver {
    ArchiveDriver { program: program.into(), list: list.iter().map(|s| s.to_string()).collect(), extract: extract.iter().map(|s| s.to_string()).collect() }
}

pub fn zip(os: &str) -> ArchiveDriver {
    if os == "win32" {
        driver("tar", &["-tf", "{archive}"], &["-xf", "{archive}", "-C", "{directory}"])
    } else {
        driver("unzip", &["-Z1", "{archive}"], &["-o", "{archive}", "-d", "{directory}"])
    }
}

pub fn zip_entry(os: &str, archive: &str, entry: &str) -> Vec<String> {
    let (program, flag) = if os == "win32" { ("tar", "-xOf") } else { ("unzip", "-p") };
    vec![program.into(), flag.into(), archive.into(), entry.into()]
}

pub fn for_format(format: &str, os: &str) -> Option<ArchiveDriver> {
    match format {
        "tar.gz" => Some(driver("tar", &["-tzf", "{archive}"], &["-xzf", "{archive}", "-C", "{directory}"])),
        "zip" => Some(zip(os)),
        _ => None,
    }
}
