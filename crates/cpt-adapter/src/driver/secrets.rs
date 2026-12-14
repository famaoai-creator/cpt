//! The OS's credential stores: which OS has one cpt keeps secrets in, what it is called,
//! and where the person's credential-store files are under the home folder (closed to
//! every session's sandbox). Pure: cpt calls the store and opens or closes the files.

/// The credential store of `os` cpt keeps secrets in, by the name a person knows it:
/// macOS, the login keychain; Windows, the Credential Manager. `None`: cpt uses none there.
pub fn os_store(os: &str) -> Option<&'static str> {
    match os {
        "darwin" => Some("the login keychain"),
        "win32" => Some("the Windows Credential Manager"),
        _ => None,
    }
}

/// The files of the person's credential stores on `os`, relative to the home folder. On
/// macOS the login keychain is read by the program itself (Security.framework opens the
/// file, then asks securityd), so a sandbox that lets a command reach
/// `com.apple.SecurityServer` still reads nothing when the file is closed.
pub fn store_files(os: &str) -> &'static [&'static str] {
    match os {
        "darwin" => &["Library/Keychains"],
        "linux" => &[".local/share/keyrings", ".local/share/kwalletd"],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_os_keeps_credentials_its_own_way() {
        assert_eq!(os_store("darwin"), Some("the login keychain"));
        assert_eq!(os_store("win32"), Some("the Windows Credential Manager"));
        assert_eq!(os_store("linux"), None);
        assert_eq!(os_store("unknown"), None);
        assert_eq!(store_files("darwin"), ["Library/Keychains"]);
        assert_eq!(store_files("linux"), [".local/share/keyrings", ".local/share/kwalletd"]);
        assert!(store_files("win32").is_empty() && store_files("unknown").is_empty());
        assert!(store_files("darwin").iter().chain(store_files("linux")).all(|f| !f.starts_with('/') && !f.contains("..")), "under the home only");
    }
}
