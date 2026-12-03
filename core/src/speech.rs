//! Reading aloud with the system's own voices, a sentence at a time, so
//! that the sentence being read can be painted as it is read.
//!
//! On macOS the voice is `say`, and on Windows PowerShell's
//! `System.Speech`: one process runs for each sentence, and the next
//! starts when it ends. On Linux and the other Unix systems it is
//! speech-dispatcher, over a connection of the app's own ([`Speaker`]).
//!
//! ponytail: a process for each sentence leaves a short pause between
//! sentences. AVSpeechSynthesizer and WinRT report each word as it is
//! spoken, and are the upgrade if the pause or the sentence granularity
//! matters.

use crate::render::PageText;

#[cfg(unix)]
mod ssip;
#[cfg(unix)]
pub use ssip::Speaker;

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
/// until the process is killed.
#[cfg(any(target_os = "macos", target_os = "windows"))]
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
        let words = words.to_owned();
        std::thread::spawn(move || input.write_all(words.as_bytes()));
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

/// What reads aloud, for a notice that says it could not.
pub const VOICE: &str = if cfg!(target_os = "macos") {
    "say"
} else if cfg!(target_os = "windows") {
    "PowerShell"
} else {
    "speech-dispatcher"
};
