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

/// Starts the system's voice reading `words`. It reads until it ends, or
/// until the process is killed and [`hush`] is called.
pub fn speak(words: &str) -> std::io::Result<std::process::Child> {
    use std::process::{Command, Stdio};
    #[cfg(target_os = "macos")]
    let (mut command, words) = (Command::new("say"), &unbracketed(words));
    // ponytail: PowerShell starts and loads System.Speech again for every
    // sentence, which takes a moment each time. One process that lives as
    // long as the reading and is handed each sentence in turn is the
    // upgrade.
    #[cfg(target_os = "windows")]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new("powershell");
        command.args([
            "-NoProfile",
            "-Command",
            "[Console]::InputEncoding = [Text.Encoding]::UTF8; \
             Add-Type -AssemblyName System.Speech; \
             (New-Object System.Speech.Synthesis.SpeechSynthesizer).Speak([Console]::In.ReadToEnd())",
        ]);
        // Otherwise a console window opens for every sentence.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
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
    // options. They are written on a thread of their own, since a long
    // sentence can fill the pipe before the voice begins to read it.
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut input) = child.stdin.take() {
        use std::io::Write;
        if cfg!(any(target_os = "macos", target_os = "windows")) {
            let words = words.to_owned();
            std::thread::spawn(move || input.write_all(words.as_bytes()));
        }
    }
    Ok(child)
}

/// `words` with a space between any two opening brackets in a row, since
/// macOS's `say` obeys what a document puts between `[[` and `]]`, such as
/// `[[volm 0]]` or `[[slnc 60000]]`.
pub fn unbracketed(words: &str) -> String {
    let mut out = String::with_capacity(words.len());
    for c in words.chars() {
        if c == '[' && out.ends_with('[') {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// Stops speech-dispatcher reading on Linux, where killing `spd-say` leaves
/// the daemon reading the words it was handed. It waits until the daemon has
/// stopped, so that the next sentence does not queue behind the old one.
/// Elsewhere the voice is the process, and killing it is enough.
///
/// ponytail: `spd-say -C` cancels what every program has asked
/// speech-dispatcher to say, a screen reader's too. A connection of our own
/// over SSIP, which cancels only our messages, is the upgrade.
pub fn hush() {
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        use std::process::{Command, Stdio};
        let _ = Command::new("spd-say")
            .arg("-C")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// The command [`speak`] runs, for a notice that says it is missing.
pub const VOICE: &str = if cfg!(target_os = "macos") {
    "say"
} else if cfg!(target_os = "windows") {
    "PowerShell"
} else {
    "spd-say, from speech-dispatcher"
};
