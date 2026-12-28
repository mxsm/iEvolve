//! Opens the draft in the editor of the user.
use std::{fs, path::Path, process::Command};

/// The editor from the environment, as Git and other tools use it.
fn configured() -> Option<String> {
    ["VISUAL", "EDITOR"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.trim().is_empty())
}

/// Split a program from its arguments. Quotes keep spaces together. A
/// backslash is an ordinary character, because it separates Windows folders.
fn words(line: &str) -> Vec<String> {
    let mut words = vec![];
    let mut word: Option<String> = None;
    let mut quote = None;
    for c in line.chars() {
        match quote {
            Some(end) if c == end => quote = None,
            Some(_) => word.get_or_insert_default().push(c),
            None if matches!(c, '"' | '\'') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => words.extend(word.take()),
            None => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

/// Windows starts only `.exe` files without their extension. Editors such as
/// `code` are scripts.
#[cfg(windows)]
fn program(name: &str) -> std::path::PathBuf {
    let paths = std::env::var_os("PATH").unwrap_or_default();
    let folders = std::env::split_paths(&paths).filter(|folder| folder.is_absolute());
    let folders: Vec<_> = if name.contains(['/', '\\']) {
        vec![std::path::PathBuf::new()]
    } else {
        folders.collect()
    };
    folders
        .iter()
        .flat_map(|folder| ["", ".exe", ".cmd", ".bat", ".com"].map(|end| (folder, end)))
        .map(|(folder, end)| folder.join(format!("{name}{end}")))
        .find(|path| path.extension().is_some() && path.is_file())
        .unwrap_or_else(|| name.into())
}

#[cfg(not(windows))]
fn program(name: &str) -> std::path::PathBuf {
    name.into()
}

/// Let the user change the text. The temporary file is gone afterwards.
pub(crate) fn edit(text: &str) -> Result<String, String> {
    edit_with(&configured().ok_or("editor_missing")?, text, None)
}

fn edit_with(editor: &str, text: &str, parent: Option<&Path>) -> Result<String, String> {
    let words = if Path::new(editor).is_file() {
        vec![editor.to_owned()]
    } else {
        words(editor)
    };
    let (name, arguments) = words.split_first().ok_or("editor_missing")?;
    let failed = |_| "editor_failed".to_owned();
    // On Unix, only the user can open this folder.
    let folder = match parent {
        Some(parent) => tempfile::tempdir_in(parent),
        None => tempfile::tempdir(),
    }
    .map_err(failed)?;
    let file = folder.path().join("message.md");
    fs::write(&file, text).map_err(failed)?;
    keep_running();
    let status = Command::new(program(name))
        .args(arguments)
        .arg(&file)
        .status()
        .map_err(|_| "editor_missing")?;
    let edited = fs::read(&file);
    folder.close().map_err(failed)?;
    if !status.success() {
        return Err("editor_failed".into());
    }
    let edited = String::from_utf8(edited.map_err(failed)?).map_err(|_| "editor_failed")?;
    let edited = edited.trim_start_matches('\u{feff}');
    Ok(crate::composer::layout::clean(edited)
        .trim_end_matches('\n')
        .to_owned())
}

/// The terminal sends Ctrl+C to every program in it. It must reach the editor
/// but not end this one.
fn keep_running() {
    // The interface already runs inside a runtime, which cannot start another
    // one on the same thread.
    let installed = std::thread::spawn(|| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        // The handler stays installed after its first poll.
        runtime.block_on(async {
            tokio::select! {
                biased;
                _ = tokio::signal::ctrl_c() => {}
                () = std::future::ready(()) => {}
            }
        });
        std::io::Result::Ok(())
    });
    let _ = installed.join();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_editor_can_have_arguments_and_spaces() {
        assert_eq!(words("code --wait"), ["code", "--wait"]);
        assert_eq!(
            words(r#""C:\Program Files\vim\vim.exe" -c 'set tw=0' "" "#),
            [r"C:\Program Files\vim\vim.exe", "-c", "set tw=0", ""]
        );
        assert!(words("  ").is_empty());
    }

    #[test]
    fn the_temporary_file_is_removed_in_every_case() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let (tools, files) = (dir.path().join("my tools"), dir.path().join("files"));
        fs::create_dir(&tools)?;
        fs::create_dir(&files)?;
        let write = |name: &str, body: &str| -> std::io::Result<String> {
            let path = tools.join(if cfg!(windows) {
                format!("{name}.cmd")
            } else {
                name.to_owned()
            });
            let start = if cfg!(windows) {
                "@echo off\r\n"
            } else {
                "#!/bin/sh\n"
            };
            fs::write(&path, format!("{start}{body}\n"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
            }
            Ok(path.to_string_lossy().into_owned())
        };
        let (add, fail) = if cfg!(windows) {
            ("echo more>>%2", "exit /b 3")
        } else {
            ("echo more >> \"$2\"", "exit 3")
        };
        let good = format!("\"{}\" -x", write("good", add)?);
        let runtime = tokio::runtime::Builder::new_current_thread().build()?;
        let edited = runtime
            .block_on(async { edit_with(&good, "first 第一行\n\tsecond\n", Some(&files)) });
        assert_eq!(edited.as_deref(), Ok("first 第一行\n\tsecond\nmore"));
        let bad = write("bad", fail)?;
        for (editor, code) in [
            (bad.as_str(), "editor_failed"),
            ("no-such-editor --wait", "editor_missing"),
        ] {
            assert_eq!(edit_with(editor, "x", Some(&files)), Err(code.into()));
        }
        assert_eq!(fs::read_dir(&files)?.count(), 0);
        Ok(())
    }
}
