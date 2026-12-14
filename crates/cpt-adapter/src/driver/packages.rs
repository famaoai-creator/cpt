//! The OS's installer packages: the commands that check and install a signed package, and
//! how the signature check's answer reads. Pure: cpt runs the commands (the person types
//! the administrator password), bounds them, and decides whether to install.

/// Argv installing a signed installer package `pkg` system-wide (macOS: `sudo installer`).
/// `None` where cpt installs no packages.
pub fn install_argv(os: &str, pkg: &str) -> Option<Vec<String>> {
    match os {
        "darwin" => Some(vec!["/usr/bin/sudo".into(), "/usr/sbin/installer".into(), "-pkg".into(), pkg.into(), "-target".into(), "/".into()]),
        _ => None,
    }
}

/// Argv printing the signature of package `pkg` (`pkgutil --check-signature`). `None` where
/// cpt checks no package signature.
pub fn signature_argv(os: &str, pkg: &str) -> Option<Vec<String>> {
    match os {
        "darwin" => Some(vec!["/usr/sbin/pkgutil".into(), "--check-signature".into(), pkg.into()]),
        _ => None,
    }
}

/// Whether the answer of [`signature_argv`] says: signed with a Developer ID for
/// distribution, notarized, and the first certificate (the signer) contains `signer`.
pub fn signed_by(answer: &str, signer: &str) -> Result<(), String> {
    if !answer.contains("Status: signed by a developer certificate issued by Apple for distribution") {
        return Err("not signed with a Developer ID for distribution".into());
    }
    if !answer.contains("Notarization: trusted by the Apple notary service") {
        return Err("not notarized".into());
    }
    let first = answer.lines().map(str::trim).find(|l| l.starts_with("1. ")).unwrap_or("");
    if signer.is_empty() || !first.contains(signer) {
        return Err(format!("signed by {:?}, not {signer:?}", first.trim_start_matches("1. ")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "Package \"c.pkg\":\n   Status: signed by a developer certificate issued by Apple for distribution\n   Notarization: trusted by the Apple notary service\n   Signed with a trusted timestamp on: 2025-01-01 00:00:00 +0000\n   Certificate Chain:\n    1. Developer ID Installer: Apple Inc. - Containerization (UPBK2H6LZM)\n       Expires: 2030-01-01 00:00:00 +0000\n    2. Developer ID Certification Authority\n    3. Apple Root CA\n";

    #[test]
    fn only_macos_checks_and_installs_packages() {
        assert_eq!(install_argv("darwin", "/t/c.pkg").unwrap(), ["/usr/bin/sudo", "/usr/sbin/installer", "-pkg", "/t/c.pkg", "-target", "/"]);
        assert_eq!(signature_argv("darwin", "/t/c.pkg").unwrap(), ["/usr/sbin/pkgutil", "--check-signature", "/t/c.pkg"]);
        for os in ["linux", "win32", "unknown"] {
            assert!(install_argv(os, "/t/c.pkg").is_none() && signature_argv(os, "/t/c.pkg").is_none());
        }
    }

    #[test]
    fn a_package_is_signed_by_its_signer_only_when_notarized_for_distribution() {
        assert_eq!(signed_by(GOOD, "(UPBK2H6LZM)"), Ok(()));
        assert_eq!(
            signed_by(GOOD, "(OTHERTEAM1)").unwrap_err(),
            "signed by \"Developer ID Installer: Apple Inc. - Containerization (UPBK2H6LZM)\", not \"(OTHERTEAM1)\""
        );
        assert!(signed_by(GOOD, "").is_err(), "no signer named, none accepted");
        assert_eq!(signed_by(&GOOD.replace("   Notarization: trusted by the Apple notary service\n", ""), "(UPBK2H6LZM)").unwrap_err(), "not notarized");
        let unsigned = "Package \"c.pkg\":\n   Status: no signature\n";
        assert_eq!(signed_by(unsigned, "(UPBK2H6LZM)").unwrap_err(), "not signed with a Developer ID for distribution");
        // The signer named lower in the chain does not count.
        let lower = GOOD.replace(
            "1. Developer ID Installer: Apple Inc. - Containerization (UPBK2H6LZM)",
            "1. Developer ID Installer: Someone (AAAAAAAAAA)\n    9. (UPBK2H6LZM)",
        );
        assert!(signed_by(&lower, "(UPBK2H6LZM)").is_err());
    }
}
