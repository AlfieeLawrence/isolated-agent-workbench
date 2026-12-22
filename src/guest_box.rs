use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const HOST_BOX_DIR_NAME: &str = "guest-box";
pub const GUEST_BOX_PATH: &str = "/home/guest/box";
pub const GUEST_WORKSPACE_PATH: &str = "/home/guest/box/workspace";
pub const GUEST_BROWSER_PROFILE_PATH: &str = "/home/guest/.browser-profile";

pub fn host_box_dir(project_root: &Path) -> PathBuf {
    project_root.join(HOST_BOX_DIR_NAME)
}

pub fn ensure_host_box(project_root: &Path) -> io::Result<PathBuf> {
    let box_dir = host_box_dir(project_root);
    fs::create_dir_all(box_dir.join("workspace"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&box_dir, fs::Permissions::from_mode(0o777));
        let _ = fs::set_permissions(box_dir.join("workspace"), fs::Permissions::from_mode(0o777));
    }
    let readme = box_dir.join("README.txt");
    if !readme.exists() {
        fs::write(
            readme,
            "This folder is the guest box. Put test files here. Retrieve results from here.\n\
             Do not point this folder at your home directory, browser profile, or live project files.\n",
        )?;
    }
    Ok(box_dir)
}

pub fn guest_network_allowed() -> bool {
    matches!(
        std::env::var("WORKBENCH_GUEST_ALLOW_NETWORK")
            .ok()
            .as_deref(),
        Some("1") | Some("true") | Some("yes")
    )
}

#[cfg(test)]
mod tests {
    use super::{GUEST_BOX_PATH, HOST_BOX_DIR_NAME, ensure_host_box, host_box_dir};
    use std::fs;

    #[test]
    fn creates_a_dedicated_box_and_workspace() {
        let root = std::env::temp_dir().join(format!("guest-box-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let box_dir = ensure_host_box(&root).unwrap();
        assert_eq!(box_dir, host_box_dir(&root));
        assert!(box_dir.ends_with(HOST_BOX_DIR_NAME));
        assert!(box_dir.join("workspace").is_dir());
        assert_eq!(GUEST_BOX_PATH, "/home/guest/box");
        let _ = fs::remove_dir_all(&root);
    }
}
