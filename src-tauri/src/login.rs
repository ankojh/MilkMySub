//! Read the OS registration directly. Only an explicit change may write it.
use std::path::Path;

#[cfg(unix)]
pub fn registration(path: &Path, change: Option<bool>) -> Option<bool> {
    let login = auto_launch::AutoLaunchBuilder::new()
        .set_app_name("MilkMySub")
        .set_app_path(path.to_str()?)
        .build()
        .ok()?;
    match change {
        Some(true) => login.enable().ok()?,
        Some(false) => login.disable().ok()?,
        None => (),
    }
    login.is_enabled().ok()
}

// auto-launch's Windows removal also attempts the machine-wide key.
#[cfg(windows)]
pub fn registration(path: &Path, change: Option<bool>) -> Option<bool> {
    use windows_registry::CURRENT_USER;
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "MilkMySub";
    match change {
        Some(true) => CURRENT_USER
            .create(RUN)
            .ok()?
            .set_string(NAME, format!("\"{}\"", path.to_str()?))
            .ok()?,
        Some(false) => CURRENT_USER.create(RUN).ok()?.remove_value(NAME).ok()?,
        None => (),
    }
    match CURRENT_USER.open(RUN).and_then(|key| key.get_string(NAME)) {
        Ok(_) => Some(true),
        Err(e) if e.code().0 == 0x80070002_u32 as i32 => Some(false),
        Err(_) => None,
    }
}

#[cfg(target_os = "linux")]
#[test]
fn temporary_login_registration() {
    // Isolate HOME from every other test, even under parallel cargo test.
    if let Some(folder) = std::env::var_os("MMS_TEST_LOGIN_HOME") {
        let home = std::path::PathBuf::from(folder);
        assert_eq!(dirs::home_dir().unwrap(), home);
        assert!(home.starts_with(std::env::temp_dir()));
        let old = home.join("old/Milk My Sub");
        let new = home.join("new/Milk My Sub");
        assert_eq!(registration(&old, None), Some(false));
        assert!(!home.join(".config").exists());
        assert_eq!(registration(&old, Some(true)), Some(true));
        let autostart = home.join(".config/autostart");
        let entry = autostart.join("MilkMySub.desktop");
        let read = || std::fs::read_to_string(&entry).unwrap();
        assert!(read().contains("old/Milk My Sub"));
        assert_eq!(registration(&new, Some(true)), Some(true));
        assert_eq!(std::fs::read_dir(&autostart).unwrap().count(), 1);
        let updated = read();
        assert!(updated.contains("new/Milk My Sub"));
        assert!(!updated.contains("old/Milk My Sub"));
        assert_eq!(registration(&new, Some(false)), Some(false));
        assert!(!entry.exists());
        return;
    }
    let home = tempfile::tempdir().unwrap();
    assert!(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "login::temporary_login_registration"])
            .env("MMS_TEST_LOGIN_HOME", home.path())
            .env("HOME", home.path())
            .status()
            .unwrap()
            .success()
    );
}
