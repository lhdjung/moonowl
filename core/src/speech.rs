//! Reading aloud with the system's own voices, a sentence at a time, so
//! that the sentence being read can be painted as it is read.
//!
//! The voice is the system's speech command: `say` on macOS,
//! `spd-say` (speech-dispatcher) on Linux, and PowerShell's
//! `System.Speech` on Windows. One runs for each sentence, and the next
//! starts when it ends.
//!
//! ponytail: a process for each sentence leaves a short pause between
//! sentences. AVSpeechSynthesizer and WinRT report each word as it is
//! spoken, and are the upgrade if the pause or the sentence granularity
//! matters.

use crate::render::PageText;

/// The next sentence on a page that begins at `from` or after it, as the
/// range of its characters. `None` when only blanks are left on the page.
pub fn sentence_from(text: &PageText, from: usize) -> Option<(usize, usize)> {
    let chars = &text.chars;
    let mut at = from;
    loop {
        let start = (at..chars.len()).find(|&i| !crate::select::blank(chars[i]))?;
        let (begins, ends) = crate::select::sentence_around(text, start);
        if ends > start {
            return Some((begins.max(start), ends));
        }
        at = start + 1;
    }
}

/// Starts the system's voice reading `words`. It reads until it ends or
/// until the process is killed.
pub fn speak(words: &str) -> std::io::Result<std::process::Child> {
    use std::process::{Command, Stdio};
    #[cfg(target_os = "macos")]
    let mut command = Command::new("say");
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = Command::new("powershell");
        command.args([
            "-NoProfile",
            "-Command",
            "Add-Type -AssemblyName System.Speech; \
             (New-Object System.Speech.Synthesis.SpeechSynthesizer).Speak([Console]::In.ReadToEnd())",
        ]);
        command
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = {
        // spd-say takes the words as an argument, and `-w` waits until they
        // have been spoken.
        let mut command = Command::new("spd-say");
        command.args(["-w", "--", words]);
        command
    };
    // The words go in on standard input, where nothing reads them as
    // options.
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut input) = child.stdin.take() {
        use std::io::Write;
        if cfg!(any(target_os = "macos", target_os = "windows")) {
            let _ = input.write_all(words.as_bytes());
        }
    }
    Ok(child)
}

/// The command [`speak`] runs, for a notice that says it is missing.
pub const VOICE: &str = if cfg!(target_os = "macos") {
    "say"
} else if cfg!(target_os = "windows") {
    "PowerShell"
} else {
    "spd-say, from speech-dispatcher"
};
