//! What Keyward adds to a remote shell for the sessions that ask for it: the
//! same prompt on every server, and marks around each command.

const SCRIPT: &str = include_str!("prompt.sh");

/// The command to run instead of asking for a shell. The user's own shell reads
/// it, so the script travels as one quoted argument to `sh`.
pub(crate) fn command(style: bool, blocks: bool) -> String {
    let script = format!(
        "KEYWARD_STYLE={} KEYWARD_BLOCKS={}\n{SCRIPT}",
        u8::from(style),
        u8::from(blocks)
    );
    format!("exec sh -c '{}'", script.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn the_script_survives_quoting_through_the_user_shell() {
        let home = tempfile::tempdir().unwrap();
        // `/bin/echo` stands in for the login shell and prints how it was started.
        let output = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(command(true, true))
            .env("SHELL", "/bin/echo")
            .env("HOME", home.path())
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).ends_with("-l\n"));
        // fish, unlike `sh`, also reads a doubled backslash inside quotes.
        assert!(!SCRIPT.contains(r"\\"));
    }
}
