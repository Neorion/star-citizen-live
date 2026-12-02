//! Starting the installer, only ever after the user's click.

use crate::{failed, UpdateError};
use std::path::{Path, PathBuf};
use std::process::Command;

fn msiexec() -> PathBuf {
    // The full path, so a stray msiexec.exe on PATH or in the working
    // folder is never the one started.
    let root = std::env::var_os("SystemRoot")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32").join("msiexec.exe")
}

/// `msiexec /i <msi> /qb`: basic UI (a progress bar, no wizard). The MSI
/// itself is built per-user (no elevation); nothing here asks for admin.
pub fn install_command(msi: &Path) -> Command {
    let mut cmd = Command::new(msiexec());
    cmd.arg("/i").arg(msi).arg("/qb");
    cmd
}

/// Start the installer for an MSI that [`crate::verify_ready`] has just
/// passed, without waiting for it. The caller exits the app right after so
/// the installer can replace its files. Windows only.
pub fn launch_installer(msi: &Path) -> Result<(), UpdateError> {
    if !cfg!(windows) {
        return Err(UpdateError::Failed(
            "installing updates works on Windows only".into(),
        ));
    }
    install_command(msi)
        .spawn()
        .map(|_| ())
        .map_err(|e| failed("starting the installer", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_shape() {
        let cmd = install_command(Path::new("C:/data/GoonCitizen-rs/updates/x.msi"));
        assert!(cmd.get_program().to_string_lossy().ends_with("msiexec.exe"));
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert_eq!(args, ["/i", "C:/data/GoonCitizen-rs/updates/x.msi", "/qb"]);
    }

    #[cfg(not(windows))]
    #[test]
    fn not_on_other_platforms() {
        assert!(launch_installer(Path::new("/nonexistent.msi")).is_err());
    }
}
