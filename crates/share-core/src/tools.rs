//! Optional external tools (ffmpeg) detection.
//!
//! Nothing is bundled: a configured path wins, otherwise we look on PATH.
//! Missing tools simply disable the features that need them.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Keeps console child processes (cmd.exe, ffmpeg, ffprobe) from flashing a
/// console window when the GUI app has no console of its own.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug, Default)]
pub struct Tools {
    pub ffmpeg: Option<PathBuf>,
    pub ffprobe: Option<PathBuf>,
}

impl Tools {
    pub fn detect(configured: Option<&Path>) -> Self {
        Self::detect_in(configured, std::env::var_os("PATH").as_deref())
    }

    fn detect_in(configured: Option<&Path>, path_env: Option<&OsStr>) -> Self {
        let ffmpeg = configured
            .filter(|path| works(path))
            .map(Path::to_path_buf)
            .or_else(|| which("ffmpeg", path_env));
        let ffprobe = ffmpeg.as_ref().and_then(|ffmpeg| {
            let sibling = ffmpeg.with_file_name(if cfg!(windows) {
                "ffprobe.exe"
            } else {
                "ffprobe"
            });
            if works(&sibling) {
                Some(sibling)
            } else {
                which("ffprobe", path_env)
            }
        });
        Self { ffmpeg, ffprobe }
    }

    pub fn available(&self) -> bool {
        self.ffmpeg.is_some()
    }
}

#[cfg(windows)]
fn hide_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console(_command: &mut Command) {}

/// Command for a tool, routing `cmd`/`bat` wrappers through cmd.exe.
pub fn command(tool: &Path) -> Command {
    let mut command = if cfg!(windows)
        && tool
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
    {
        let mut command = Command::new("cmd");
        command.arg("/c").arg(tool);
        command
    } else {
        Command::new(tool)
    };
    hide_console(&mut command);
    command
}

/// Runs `<tool> -version`; `cmd`/`bat` wrappers go through cmd.exe.
fn works(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    command(path)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn which(name: &str, path_env: Option<&OsStr>) -> Option<PathBuf> {
    let path_env = path_env?;
    let names: Vec<String> = if cfg!(windows) {
        vec![format!("{name}.exe"), format!("{name}.cmd"), name.to_string()]
    } else {
        vec![name.to_string()]
    };
    for dir in std::env::split_paths(path_env) {
        for candidate in &names {
            let full = dir.join(candidate);
            if works(&full) {
                return Some(full);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    fn fake_tool(dir: &Path, name: &str, ok: bool) -> PathBuf {
        let path = dir.join(name);
        let body = if ok { "@exit /b 0\r\n" } else { "@exit /b 1\r\n" };
        std::fs::write(&path, body).unwrap();
        path
    }

    #[cfg(windows)]
    #[test]
    fn configured_path_wins_when_it_runs() {
        let dir = tempfile::tempdir().unwrap();
        let good = fake_tool(dir.path(), "ffmpeg.cmd", true);
        let bad = fake_tool(dir.path(), "broken.cmd", false);
        assert_eq!(
            Tools::detect_in(Some(&good), None).ffmpeg,
            Some(good.clone())
        );
        // A broken tool falls back to the (empty) search path.
        assert!(Tools::detect_in(Some(&bad), None).ffmpeg.is_none());
        assert!(!Tools::detect_in(None, None).available());
    }

    #[cfg(windows)]
    #[test]
    fn finds_the_tool_on_the_search_path() {
        let dir = tempfile::tempdir().unwrap();
        let tool = fake_tool(dir.path(), "ffmpeg.cmd", true);
        let path = dir.path().as_os_str();
        assert_eq!(Tools::detect_in(None, Some(path)).ffmpeg, Some(tool));
    }

    #[cfg(not(windows))]
    #[test]
    fn missing_tools_are_none() {
        assert!(!Tools::detect_in(None, None).available());
    }
}
