use super::*;
use std::fs;

type Test = std::result::Result<(), Box<dyn std::error::Error>>;

#[test]
fn initial_review_limits_whole_files_and_never_lists_protected_names() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    git2::Repository::init(root)?;
    fs::write(root.join("first"), "ordinary\n")?;
    fs::write(root.join("second"), "x".repeat(150_000))?;
    fs::write(root.join("third"), "more\n")?;
    fs::write(root.join("deny"), "secret")?;
    fs::write(root.join("protected"), "blocked")?;
    let review = read(root, Target::Working, |p, b| {
        p != Path::new("deny") && b != b"blocked"
    })?;
    assert_eq!(review.omitted, ["second"]);
    assert_eq!(
        review
            .patches
            .iter()
            .map(|p| p.path.as_str())
            .collect::<Vec<_>>(),
        ["first", "third"]
    );
    assert!(review.patches[0].text.contains("+ordinary"));
    Ok(())
}

#[test]
fn gitdir_indirection_and_alternate_object_stores_are_refused() -> Test {
    let dir = tempfile::tempdir()?;
    let repo = git2::Repository::init(dir.path())?;
    let second = tempfile::tempdir()?;
    fs::write(
        second.path().join(".git"),
        format!("gitdir: {}\n", repo.path().display()),
    )?;
    assert!(read(second.path(), Target::Working, |_, _| true).is_err());
    let alt = repo.path().join("objects/info/alternates");
    fs::create_dir_all(alt.parent().ok_or("parent")?)?;
    fs::write(alt, "../other\n")?;
    assert!(read(dir.path(), Target::Working, |_, _| true).is_err());
    Ok(())
}
