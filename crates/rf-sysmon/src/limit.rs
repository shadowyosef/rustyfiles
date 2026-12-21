//! Per-program network limits through Windows' Policy-based QoS: the commands
//! that set and remove one (they need an administrator, so the page copies them
//! when the app is not elevated).
//!
//! QoS throttles a program's OUTBOUND traffic; Windows has no user-mode way to
//! limit what a program receives, and per-program use would need ETW.

use std::path::Path;

/// A stable policy name for one program (the path's hash, so a renamed policy is
/// found again).
pub fn policy_name(exe: &Path) -> String {
    let text = exe.to_string_lossy().to_lowercase();
    let hash = text.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    let stem: String = exe.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "program".into());
    let stem: String = stem.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(24).collect();
    let stem = stem.to_lowercase();
    format!("rustyfiles-limit-{stem}-{hash:08x}")
}

/// The PowerShell that throttles `exe` to `kbps` KB/s outbound (0 is refused:
/// that would be a policy of no traffic at all).
pub fn apply_command(exe: &Path, kbps: u64) -> String {
    let bits = kbps.max(1).saturating_mul(8 * 1024);
    format!(
        "New-NetQosPolicy -Name '{}' -AppPathNameMatchCondition '{}' -ThrottleRateActionBitsPerSecond {} -PolicyStore ActiveStore -Confirm:$false",
        policy_name(exe),
        exe.display(),
        bits
    )
}

/// The PowerShell that removes a program's limit.
pub fn remove_command(exe: &Path) -> String {
    format!("Remove-NetQosPolicy -Name '{}' -PolicyStore ActiveStore -Confirm:$false", policy_name(exe))
}

/// The PowerShell that lists the limits this app set.
pub fn list_command() -> String {
    "Get-NetQosPolicy -PolicyStore ActiveStore | Where-Object { $_.Name -like 'rustyfiles-limit-*' } | Format-Table Name,AppPathName,ThrottleRateAction".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_is_stable_and_per_program() {
        let a = policy_name(Path::new(r"C:\Tools\a.exe"));
        assert_eq!(a, policy_name(Path::new(r"c:\tools\A.EXE")), "Windows paths ignore case");
        assert_ne!(a, policy_name(Path::new(r"C:\Tools\b.exe")));
        assert!(a.starts_with("rustyfiles-limit-a-"));
    }

    #[test]
    fn the_rate_is_bits_per_second() {
        let cmd = apply_command(Path::new(r"C:\x\app.exe"), 100);
        assert!(cmd.contains("-ThrottleRateActionBitsPerSecond 819200"), "{cmd}");
        assert!(cmd.contains("-PolicyStore ActiveStore"));
        assert!(apply_command(Path::new(r"C:\x\app.exe"), 0).contains("8192"), "0 is raised to 1 KB/s");
    }

    #[test]
    fn remove_names_the_same_policy() {
        let exe = Path::new(r"C:\x\app.exe");
        assert!(remove_command(exe).contains(&policy_name(exe)));
    }
}
