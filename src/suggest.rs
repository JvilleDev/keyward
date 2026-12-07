//! Keyward's own list of the server's commands, offered while one is typed.

/// Asks the user's shell for every name it can run. Other shells only report
/// what is on the path. No single quotes: it travels inside them.
pub(crate) const LIST: &str = r#"exec sh -c 'case ${SHELL##*/} in
bash) exec "$SHELL" -lic "compgen -abck -A function" </dev/null ;;
zsh) exec "$SHELL" -lic "print -rl -- \${(k)commands} \${(k)aliases} \${(k)builtins} \${(k)functions}" </dev/null ;;
*) IFS=:; for dir in $PATH; do ls -1 "$dir"; done ;;
esac'"#;

/// How many are offered at once.
pub(crate) const SHOWN: usize = 6;

/// Keeps the command names, leaving out private functions and whatever the
/// startup files printed.
pub(crate) fn parse(output: &str) -> Vec<String> {
    let mut names: Vec<String> = output
        .lines()
        .filter(|name| {
            name.starts_with(|c: char| c.is_ascii_alphanumeric())
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c))
        })
        .map(str::to_owned)
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// The command name being written at the end of a line, if that is what is there.
pub(crate) fn word(line: &str) -> Option<&str> {
    let mut word = line.rsplit(['|', ';', '&']).next()?.trim_start();
    if let Some(rest) = word.strip_prefix("sudo ") {
        word = rest.trim_start();
    }
    (word.len() >= 2 && !word.contains(char::is_whitespace)).then_some(word)
}

/// The shortest names that start with the word, which is first if it is one.
pub(crate) fn matches<'a>(names: &'a [String], word: &str) -> Vec<&'a str> {
    let first = names.partition_point(|name| name.as_str() < word);
    let mut found: Vec<&str> = names[first..]
        .iter()
        .map(String::as_str)
        .take_while(|name| name.starts_with(word))
        .collect();
    found.sort_by_key(|name| name.len());
    found.truncate(SHOWN);
    // Nothing to offer once the only match is already written.
    if found == [word] {
        found.clear();
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_the_commands_that_complete_the_word_being_typed() {
        let names = parse("gitk\ngit\n_private\nWelcome to the server\ngit\ngrep\n[\n");
        assert_eq!(names, ["git", "gitk", "grep"]);
        assert_eq!(matches(&names, "gi"), ["git", "gitk"]);
        assert!(matches(&names, "grep").is_empty());
        assert_eq!(word("ls | sudo gr"), Some("gr"));
        assert_eq!(word("git st"), None);
        assert_eq!(word("g"), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_listing_runs_in_a_real_shell() {
        for shell in ["/bin/bash", "/bin/zsh", "/bin/sh"] {
            if !std::path::Path::new(shell).exists() {
                continue;
            }
            let home = tempfile::tempdir().unwrap();
            let output = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(LIST)
                .env("SHELL", shell)
                .env("HOME", home.path())
                .output()
                .unwrap();
            let names = parse(&String::from_utf8_lossy(&output.stdout));
            assert!(!matches(&names, "gre").is_empty(), "{shell}");
        }
    }
}
