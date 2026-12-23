use std::{
    fs,
    io::{self, Write},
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
        // The guest can replace this folder with a link to anywhere on the host.
        let workspace = box_dir.join("workspace");
        if fs::symlink_metadata(&workspace).is_ok_and(|meta| meta.is_dir()) {
            let _ = fs::set_permissions(workspace, fs::Permissions::from_mode(0o777));
        }
    }
    // Creates it only when nothing has that name, and never writes through a link.
    if let Ok(mut readme) = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(box_dir.join("README.txt"))
    {
        readme.write_all(
            b"This folder is the guest box. Put test files here. Retrieve results from here.\n\
              Do not point this folder at your home directory, browser profile, or live project files.\n",
        )?;
    }
    Ok(box_dir)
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

    #[cfg(unix)]
    #[test]
    fn links_left_by_the_guest_do_not_touch_the_host() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = std::env::temp_dir().join(format!("guest-box-links-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let private = root.join("private");
        fs::create_dir_all(&private).unwrap();
        fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).unwrap();
        let box_dir = host_box_dir(&root);
        fs::create_dir_all(&box_dir).unwrap();
        symlink(&private, box_dir.join("workspace")).unwrap();
        symlink(root.join("new-file"), box_dir.join("README.txt")).unwrap();
        ensure_host_box(&root).unwrap();
        assert_eq!(
            fs::metadata(&private).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert!(!root.join("new-file").exists());
        let _ = fs::remove_dir_all(&root);
    }
}
