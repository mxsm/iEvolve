use super::*;
use std::os::windows::fs::symlink_dir;

fn local_directory() -> io::Result<tempfile::TempDir> {
    let temp = std::env::temp_dir();
    let parent = winsafe::GetLongPathName(temp.to_str().ok_or_else(unavailable)?)
        .map_err(|_| unavailable())?;
    tempfile::tempdir_in(parent)
}

fn abandon(root: &mut CopyRoot) -> PathBuf {
    drop(root.owner.take());
    root.path.clone()
}

#[test]
fn busy_files_keep_the_lease_until_removal_can_finish() -> io::Result<()> {
    let temp = local_directory()?;
    let root = CopyRoot::new(temp.path())?;
    let path = root.path.clone();
    let held = File::options()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(path.join("scratch/held"))?;
    assert!(root.close().is_err());
    assert!(!path.join("work").try_exists()?);
    let live = CopyRoot::new(temp.path())?;
    assert!(path.join(LEASE).try_exists()?);
    drop(held);
    let next = CopyRoot::new(temp.path())?;
    assert!(!path.try_exists()?);
    assert!(live.path.join("work").is_dir());
    let dropped = next.path.clone();
    drop(next);
    assert!(!dropped.try_exists()?);
    live.close()
}

#[test]
fn a_prefix_or_copied_ticket_does_not_establish_ownership() -> io::Result<()> {
    let temp = local_directory()?;
    let mut root = CopyRoot::new(temp.path())?;
    let path = abandon(&mut root);
    let ticket = path.join(LEASE);
    let foreign = temp
        .path()
        .join(CACHE)
        .join(format!("{PREFIX}{}", "a".repeat(RANDOM)));
    fs::create_dir_all(foreign.join("work"))?;
    fs::write(foreign.join("work/file"), "unrelated")?;
    fs::copy(&ticket, foreign.join(LEASE))?;
    // Keep the original file alive. Replacing the ticket with identical
    // content must fail the NTFS file identity check.
    fs::rename(&ticket, temp.path().join("original"))?;
    fs::copy(temp.path().join("original"), &ticket)?;
    let next = CopyRoot::new(temp.path())?;
    assert_eq!(fs::read(foreign.join("work/file"))?, b"unrelated");
    assert!(ticket.try_exists()?);
    assert!(path.join("work").is_dir());
    next.close()
}

#[test]
fn a_substituted_directory_or_link_invalidates_the_whole_record() -> io::Result<()> {
    let temp = local_directory()?;
    let mut root = CopyRoot::new(temp.path())?;
    let path = abandon(&mut root);
    let scratch = path.join("scratch");
    fs::rename(&scratch, temp.path().join("original"))?;
    fs::create_dir(&scratch)?;
    fs::write(scratch.join("keep"), "untouched")?;
    CopyRoot::new(temp.path())?.close()?;
    assert!(path.join("work").is_dir());
    assert_eq!(fs::read(scratch.join("keep"))?, b"untouched");
    let outside = temp.path().join("outside");
    fs::rename(&scratch, &outside)?;
    symlink_dir(&outside, &scratch)?;
    CopyRoot::new(temp.path())?.close()?;
    assert!(path.join("work").is_dir());
    assert_eq!(fs::read(outside.join("keep"))?, b"untouched");
    Ok(())
}

#[test]
fn cleanup_unlinks_directory_links_without_following_them() -> io::Result<()> {
    let temp = local_directory()?;
    let outside = temp.path().join("outside");
    fs::create_dir(&outside)?;
    fs::write(outside.join("keep"), "untouched")?;
    let root = CopyRoot::new(temp.path())?;
    let work = root.path.join("work");
    fs::create_dir(work.join("nested"))?;
    symlink_dir(&outside, work.join("link"))?;
    symlink_dir(&outside, work.join("nested/link"))?;
    fs::hard_link(outside.join("keep"), work.join("hardlink"))?;
    let junction = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J", "junction", r"..\..\..\outside"])
        .current_dir(&work)
        .output()?;
    assert!(junction.status.success());
    assert_eq!(fs::read(work.join("junction/keep"))?, b"untouched");
    root.close()?;
    assert_eq!(fs::read(outside.join("keep"))?, b"untouched");
    Ok(())
}

#[test]
fn a_redirected_cache_does_not_admit_new_work_or_recovery() -> io::Result<()> {
    let temp = local_directory()?;
    let mut root = CopyRoot::new(temp.path())?;
    let path = abandon(&mut root);
    drop(root);
    let other = temp.path().join("other");
    fs::create_dir(&other)?;
    symlink_dir(temp.path().join(CACHE), other.join(CACHE))?;
    assert!(CopyRoot::new(&other).is_err());
    assert!(path.join("work").is_dir());
    Ok(())
}
