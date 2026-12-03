use crate::pipeline::PipelineError;
use std::path::{Path, PathBuf};
use std::process::Command;

const KEYNOTE_APP_PATH: &str = "/Applications/Keynote.app";

/// Keynote at its usual place, or anywhere Spotlight knows it by its bundle
/// id (a second disk, ~/Applications, a renamed copy): `AppleScript`'s
/// `tell application "Keynote"` finds it there too.
pub fn is_keynote_installed() -> bool {
    is_app_installed_at(Path::new(KEYNOTE_APP_PATH))
        || Command::new("/usr/bin/mdfind")
            .arg("kMDItemCFBundleIdentifier == 'com.apple.iWork.Keynote'")
            .output()
            .is_ok_and(|out| out.status.success() && !out.stdout.trim_ascii().is_empty())
}

/// Split out from `is_keynote_installed` purely so the true/false branches
/// can be exercised deterministically in a test, without depending on
/// whether Keynote happens to be installed on the machine running it.
fn is_app_installed_at(path: &Path) -> bool {
    path.exists()
}

/// Escapes a path for interpolation into a double-quoted `AppleScript` string
/// literal. Without this, a filename containing `"` breaks out of the
/// `POSIX file "..."` literal and lets arbitrary `AppleScript` run via
/// `osascript -e` (e.g. a crafted `.key` filename could smuggle a
/// `do shell script` call).
fn escape_applescript_string(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

pub fn export_key_to_pptx(path: &Path) -> Result<PathBuf, PipelineError> {
    if !is_keynote_installed() {
        return Err(PipelineError::KeynoteNotInstalled);
    }

    let out_dir = std::env::temp_dir().join("presenter-kit-keynote-export");
    std::fs::create_dir_all(&out_dir)?;
    let out_path = out_dir.join(format!(
        "{}.pptx",
        path.file_stem().and_then(|s| s.to_str()).unwrap_or("presentation")
    ));

    let script = format!(
        r#"
        set inputPath to POSIX file "{}"
        set outputPath to POSIX file "{}"
        tell application "Keynote"
            set theDoc to open inputPath
            export theDoc to outputPath as Microsoft PowerPoint
            close theDoc saving no
        end tell
        "#,
        escape_applescript_string(&path.display().to_string()),
        escape_applescript_string(&out_path.display().to_string())
    );

    let output = Command::new("osascript")
        .arg("-e")
        .arg(&script)
        .output()
        .map_err(|e| PipelineError::KeynoteExportFailed(e.to_string()))?;

    if !output.status.success() {
        return Err(PipelineError::KeynoteExportFailed(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }
    if !out_path.exists() {
        return Err(PipelineError::KeynoteExportFailed(
            "osascript reported success but no pptx was written".into(),
        ));
    }

    Ok(out_path)
}

#[cfg(test)]
#[allow(clippy::unnecessary_wraps, reason = "rust-testing: every test returns Result, even one with nothing to propagate")]
mod tests {
    use super::*;

    #[test]
    fn test_is_app_installed_at_reports_true_for_a_path_that_exists() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("presenter-kit-keynote-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;

        assert!(is_app_installed_at(&dir), "{} exists", dir.display());

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn test_is_app_installed_at_reports_false_for_a_path_that_does_not_exist() -> Result<(), Box<dyn std::error::Error>> {
        let missing = std::env::temp_dir().join("presenter-kit-definitely-does-not-exist-12345");
        assert!(!is_app_installed_at(&missing), "{} does not exist", missing.display());
        Ok(())
    }

    #[test]
    fn test_escape_applescript_string_escapes_quotes_and_backslashes() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(
            escape_applescript_string(r#"/tmp/evil" as text) -- injected"#),
            r#"/tmp/evil\" as text) -- injected"#
        );
        assert_eq!(escape_applescript_string(r"C:\path"), r"C:\\path");
        Ok(())
    }
}
