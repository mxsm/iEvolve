use super::*;
use secrecy::ExposeSecret;

pub(in crate::agents::dsh) const SAMPLE: &str = "version: 1
records:
  deepseek-account-platform/unused:
    kind: grant
    payload:
      version: 1
      token: irrelevant
  deepseek-account-platform/default:
    kind: grant
    payload:
      version: 1
      token: test-only
      issuer: https://platform.deepseek.com
";

#[test]
fn signed_in_profile_requires_the_exact_grant_and_issuer() -> io::Result<()> {
    assert_eq!(parse(SAMPLE)?.expose_secret(), "test-only");
    for bad in [
        SAMPLE.replace("test-only", "dsh_mock_example"),
        SAMPLE.replace("test-only", "bad header"),
        SAMPLE.replace("version: 1", "version: 2"),
        SAMPLE.replace("deepseek.com", "example.org"),
        SAMPLE.replace("test-only", "test-only\n      token: other"),
        SAMPLE.replace("kind: grant", "kind: token"),
        SAMPLE.replace("deepseek-account-platform/default:", "wrong/profile:"),
        format!(
            "{SAMPLE}{}",
            &SAMPLE[SAMPLE.find("  deepseek").ok_or_else(denied)?..]
        ),
    ] {
        assert!(parse(&bad).is_err());
    }
    Ok(())
}

#[test]
fn sign_out_or_replacing_the_account_ends_the_permission() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    let profile = temp.path().join("profile");
    std::fs::create_dir(&root)?;
    std::fs::create_dir(&profile)?;
    let path = profile.join(".credentials.yaml");
    std::fs::write(&path, SAMPLE)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    assert!(Account::open(temp.path(), &profile).is_err());
    let account = Account::open(&root, &profile)?;
    assert!(account.current());
    std::fs::write(&path, SAMPLE.replace("test-only", "different"))?;
    assert!(!account.current());
    std::fs::remove_file(&path)?;
    assert!(!account.current());
    Ok(())
}
