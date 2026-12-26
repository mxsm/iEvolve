use std::{
    env,
    ffi::OsStr,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

// npm's cmd-shim template for a Node entry point without extra interpreter flags.
// Require the entire template so extra batch commands never get silently ignored.
const NODE_SHIM: &str = r#"@ECHO off
GOTO start
:find_dp0
SET dp0=%~dp0
EXIT /b
:start
SETLOCAL
CALL :find_dp0

IF EXIST "%dp0%\node.exe" (
  SET "_prog=%dp0%\node.exe"
) ELSE (
  SET "_prog=node"
  SET PATHEXT=%PATHEXT:;.JS;=;%
)

endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & "%_prog%"  "%dp0%\"#;

fn unsupported() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "unsupported Windows launcher")
}

pub(crate) fn resolve(program: &Path) -> io::Result<(PathBuf, Option<PathBuf>)> {
    resolve_in(program, &env::var_os("PATH").unwrap_or_default())
}

fn resolve_in(program: &Path, path: &OsStr) -> io::Result<(PathBuf, Option<PathBuf>)> {
    if !program.is_absolute()
        || program
            .file_name()
            .is_none_or(|name| name.as_encoded_bytes().contains(&b':'))
    {
        return Err(unsupported());
    }
    let extension = program.extension().ok_or_else(unsupported)?;
    if extension.eq_ignore_ascii_case("exe") {
        return Ok((program.to_owned(), None));
    }
    if !extension.eq_ignore_ascii_case("cmd") || !fs::symlink_metadata(program)?.is_file() {
        return Err(unsupported());
    }
    let mut text = String::new();
    const LIMIT: u64 = 16 * 1024;
    fs::File::open(program)?
        .take(LIMIT + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > LIMIT {
        return Err(unsupported());
    }
    let text = text.replace("\r\n", "\n");
    let target = text
        .strip_prefix(NODE_SHIM)
        .and_then(|s| s.strip_suffix("\" %*\n"))
        .ok_or_else(unsupported)?;
    let (root, entry) = node_entry(program.parent().ok_or_else(unsupported)?, target)?;

    // Consult absolute host PATH entries only. Do not probe the launcher
    // directory or the child's working directory for an interpreter.
    let node = env::split_paths(path)
        .filter(|dir| {
            dir.is_absolute()
                && !dir
                    .components()
                    .any(|c| c.as_os_str().eq_ignore_ascii_case("node_modules"))
        })
        .map(|dir| dir.join("node.exe"))
        .find(|exe| {
            exe.is_file()
                && exe.canonicalize().is_ok_and(|real| {
                    real.parent() != Some(&root) && !real.starts_with(root.join("node_modules"))
                })
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "node.exe not found"))?;
    Ok((node, Some(entry)))
}

fn node_entry(bin: &Path, target: &str) -> io::Result<(PathBuf, PathBuf)> {
    let (modules, relative) = if let Some(relative) = target.strip_prefix(r"..\") {
        let modules = bin.parent().ok_or_else(unsupported)?;
        if !bin.ends_with(".bin") || !modules.ends_with("node_modules") {
            return Err(unsupported());
        }
        (modules.to_owned(), relative)
    } else {
        (
            bin.join("node_modules"),
            target
                .strip_prefix(r"node_modules\")
                .ok_or_else(unsupported)?,
        )
    };
    let mut components = relative.split('\\');
    let minimum = if relative.starts_with('@') { 3 } else { 2 };
    if components.clone().count() < minimum
        || !components.all(|s| {
            !s.is_empty()
                && !s.ends_with('.')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"@._-".contains(&b))
        })
    {
        return Err(unsupported());
    }
    let root = modules.parent().ok_or_else(unsupported)?.canonicalize()?;
    let path = root.join("node_modules").join(relative);
    let entry = path.canonicalize()?;
    if entry != path
        || !entry.is_file()
        || !matches!(
            entry.extension().and_then(|e| e.to_str()),
            None | Some("js" | "mjs" | "cjs")
        )
    {
        return Err(unsupported());
    }
    Ok((root, entry))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shim(target: &str) -> String {
        format!("{NODE_SHIM}{target}\" %*\n").replace('\n', "\r\n")
    }

    #[test]
    fn npm_package_shims_resolve_to_node_and_an_absolute_entry() -> io::Result<()> {
        let root = tempfile::Builder::new()
            .prefix("launcher test ")
            .tempdir()?;
        let modules = root.path().join("node_modules");
        let bin = modules.join(".bin");
        fs::create_dir_all(&bin)?;
        let package = modules.join(r"@scope\example\bin");
        fs::create_dir_all(&package)?;
        let entry = package.join("main.cjs");
        fs::write(&entry, "#!/usr/bin/env node\nconsole.log('ok');\n")?;
        let runtime = root.path().join("runtime");
        fs::create_dir(&runtime)?;
        fs::write(runtime.join("node.exe"), b"host")?;
        fs::write(bin.join("node.exe"), b"package")?;
        fs::write(root.path().join("node.exe"), b"adjacent")?;
        let path = env::join_paths([Path::new("."), &bin, root.path(), &runtime])
            .map_err(io::Error::other)?;
        for (launcher, target) in [
            (bin.join("example.CMD"), r"..\@scope\example\bin\main.cjs"),
            (
                root.path().join("example.cmd"),
                r"node_modules\@scope\example\bin\main.cjs",
            ),
        ] {
            fs::write(&launcher, shim(target))?;
            let (node, script) = resolve_in(&launcher, &path)?;
            assert_eq!(node, runtime.join("node.exe"));
            assert_eq!(script, Some(entry.canonicalize()?));
        }
        Ok(())
    }

    #[test]
    fn never_interprets_batch_commands_or_untrusted_entry_paths() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let bin = root.path().join(r"node_modules\.bin");
        fs::create_dir_all(&bin)?;
        let launcher = bin.join("example.cmd");
        let target = r"..\example\bin.js";
        let valid = shim(target);
        fs::create_dir_all(bin.join(r"..\example"))?;
        fs::write(bin.join(target), "#!/usr/bin/env node\n")?;
        fs::write(root.path().join("outside.js"), "#!/usr/bin/env node\n")?;
        for script in [
            "@echo off\r\nnode bin.js %*".to_owned(),
            format!("@echo extra\r\n{valid}"),
            format!("{valid}@echo extra\r\n"),
            valid.replace("SETLOCAL", "echo injected"),
            valid.replace("  \"%dp0%", " --require preload.js \"%dp0%"),
            shim(r"..\example\..\..\outside.js"),
            shim(r"..\example\%TEMP%\bin.js"),
            shim(r#"..\example\bin.js" & echo extra & ""#),
            shim(r"..\example\bin.js:stream"),
        ] {
            fs::write(&launcher, script)?;
            assert!(resolve(&launcher).is_err());
        }
        let batch = bin.join("example.BaT");
        fs::write(&batch, valid)?;
        assert!(resolve(&batch).is_err());
        assert!(resolve(Path::new("relative.cmd")).is_err());
        assert!(resolve(Path::new("relative.exe")).is_err());
        let exe = std::env::current_exe()?;
        assert_eq!(resolve(&exe)?, (exe, None));
        Ok(())
    }
}
