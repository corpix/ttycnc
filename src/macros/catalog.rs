use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Builtin(&'static str),
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub source: Source,
}

impl Entry {
    pub fn script(&self) -> Result<String, String> {
        match &self.source {
            Source::Builtin(text) => Ok((*text).into()),
            Source::File(path) => {
                use std::io::Read;
                let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
                let mut source = String::new();
                file.take(262_145)
                    .read_to_string(&mut source)
                    .map_err(|e| e.to_string())?;
                if source.len() > 262_144 {
                    return Err("macro exceeds 256 KiB".into());
                }
                Ok(source)
            }
        }
    }

    pub fn gcode(&self) -> Option<&Path> {
        match &self.source {
            Source::File(path)
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("nc")) =>
            {
                Some(path)
            }
            _ => None,
        }
    }
}

pub fn builtins() -> Vec<Entry> {
    vec![
        Entry {
            name: "Probe Z".into(),
            source: Source::Builtin(super::PROBE_Z),
        },
        Entry {
            name: "Circle center".into(),
            source: Source::Builtin(super::PROBE_CIRCLE),
        },
    ]
}

pub fn list(dir: &Path) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    let read = match std::fs::read_dir(dir) {
        Ok(read) => read,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(entries),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    let mut files = Vec::new();
    for entry in read {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if !path.is_file()
            || !path.extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("rhai") || ext.eq_ignore_ascii_case("nc")
            })
        {
            continue;
        }
        files.push(Entry {
            name: entry.file_name().to_string_lossy().into_owned(),
            source: Source::File(path),
        });
    }
    files.sort_by_key(|entry| entry.name.to_lowercase());
    entries.extend(files);
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_scripts_and_gcode_and_bounds_script_size() {
        let dir = std::env::temp_dir().join(format!("ttycnc-macros-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.rhai"), "print(1);").unwrap();
        std::fs::write(dir.join("b.nc"), "G0 X1").unwrap();
        std::fs::write(dir.join("ignored.txt"), "").unwrap();
        let entries = list(&dir).unwrap();
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["a.rhai", "b.nc"]
        );
        assert_eq!(entries[0].script().unwrap(), "print(1);");
        assert_eq!(entries[1].gcode(), Some(dir.join("b.nc").as_path()));
        std::fs::write(dir.join("a.rhai"), vec![b' '; 262_145]).unwrap();
        assert!(entries[0].script().is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
