use super::t;
use std::ffi::{CStr, CString, c_char};

#[repr(C)]
#[derive(Default)]
struct Program {
    executable: *mut c_char,
    name: *mut c_char,
    team: *mut c_char,
}

unsafe extern "C" {
    fn mg_policy_program(path: *const c_char, team: bool, result: *mut Program);
    fn mg_free(s: *mut c_char);
}

impl Drop for Program {
    fn drop(&mut self) {
        for p in [self.executable, self.name, self.team] {
            // SAFETY: null or a unique allocation from realpath or strdup.
            unsafe {
                mg_free(p);
            }
        }
    }
}

pub(super) fn choose(path: &str, team: bool) -> Result<(String, String), String> {
    let invalid = || t("Choose an app or executable.", "请选择应用或可执行文件。").to_owned();
    let path = CString::new(path).map_err(|_| invalid())?;
    let mut p = Program::default();
    // SAFETY: synchronous call. We own the strings until p drops below.
    unsafe {
        mg_policy_program(path.as_ptr(), team, &mut p);
    }
    if p.executable.is_null() || p.name.is_null() {
        return Err(invalid());
    }
    if team && p.team.is_null() {
        return Err(t(
            "No team ID was found. Select Executable to use its path instead.",
            "没有找到团队 ID。可切换到「可执行文件」并重新选择应用。",
        )
        .into());
    }
    // SAFETY: both fields are checked NUL-terminated strings owned by p.
    unsafe {
        Ok((
            CStr::from_ptr(if team { p.team } else { p.executable })
                .to_string_lossy()
                .into_owned(),
            CStr::from_ptr(p.name).to_string_lossy().into_owned(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn app_selection_uses_main_executable_without_running_it() {
        let temp = tempfile::tempdir().unwrap();
        let app = temp.path().join("Notebook.app");
        let contents = app.join("Contents");
        let exe = contents.join("MacOS/notebook");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(contents.join("Info.plist"),r#"<plist version="1.0"><dict><key>CFBundleExecutable</key><string>notebook</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>"#).unwrap();
        std::fs::write(&exe, b"fixture").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let (value, name) = choose(app.to_str().unwrap(), false).unwrap();
        assert_eq!(value, exe.canonicalize().unwrap().to_string_lossy());
        assert!(name.contains("Notebook"));
        assert!(choose(app.to_str().unwrap(), true).is_err());
        assert!(choose(temp.path().to_str().unwrap(), false).is_err());
    }
}
