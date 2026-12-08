//! Reading aloud through speech-dispatcher, over a connection of our own
//! that speaks its text protocol, SSIP. Stopping cancels only the messages
//! this connection sent, never another program's, such as a screen
//! reader's.
//!
//! The connection lives on a thread of its own, since every command waits
//! for its reply. A second thread reads the socket: it hands each reply to
//! the command waiting for it, and each event (a message ended, or was
//! cancelled) to the first thread, which posts [`Event::Spoken`].
//!
//! The words come from the document, so they only ever travel inside
//! SPEAK's block of text, escaped by [`block`], and never in a command.

use crate::emit::{Event, News, Post};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

/// How long a command waits for its reply before the connection is given up.
const REPLY_WITHIN: Duration = Duration::from_secs(10);

/// How long `speech-dispatcher --spawn` may take to start the server.
const SPAWN_WITHIN: Duration = Duration::from_secs(5);

/// A connection to speech-dispatcher for one window's voice. It connects
/// when it is first asked to read, and when it is dropped it cancels what
/// it was reading and closes the connection.
pub struct Speaker {
    /// The socket, or why there is none to connect to.
    address: Result<PathBuf, String>,
    /// The program that starts speech-dispatcher: `speech-dispatcher`,
    /// found on the `PATH`, except in tests.
    program: PathBuf,
    post: Post,
    worker: std::cell::OnceCell<Sender<Job>>,
}

enum Job {
    /// Read the words, which stops what was being read, or only stop with
    /// `None`. The token comes back in [`Event::Spoken`].
    Say(Option<String>, u64),
    /// Connection `.0` sent an event with this code about this message.
    Heard(u64, u16, String),
    /// Connection `.0` has closed.
    Gone(u64),
    /// The speaker has been dropped. The worker answers on the sender once
    /// it has cancelled what was being read.
    Close(Sender<()>),
}

impl Speaker {
    /// A speaker for speech-dispatcher where [`address`] says it listens.
    pub fn new(post: Post) -> Self {
        let mut speaker = Self::at(PathBuf::new(), post);
        speaker.address = address();
        speaker
    }

    /// A speaker for the speech-dispatcher listening on the socket at
    /// `address`.
    pub fn at(address: PathBuf, post: Post) -> Self {
        Speaker {
            address: Ok(address),
            program: "speech-dispatcher".into(),
            post,
            worker: Default::default(),
        }
    }

    /// The same, started by `program` rather than speech-dispatcher.
    #[cfg(test)]
    fn starting(mut self, program: PathBuf) -> Self {
        self.program = program;
        self
    }

    /// Reads `words`, stopping whatever was being read, or stops with
    /// `None`. When the words have been read, or could not be, it posts
    /// [`Event::Spoken`] with `token`. Refused at once, with a sentence for
    /// the notice, where nothing listens and speech-dispatcher is not
    /// installed to be started.
    pub fn say(&self, words: Option<String>, token: u64) -> Result<(), String> {
        if words.is_none() && self.worker.get().is_none() {
            return Ok(());
        }
        let address = self.address.clone()?;
        if words.is_some() && !address.exists() && !installed() {
            return Err("Reading aloud needs speech-dispatcher, which is not installed.".into());
        }
        let worker = self.worker.get_or_init(|| {
            let (jobs, waiting) = channel();
            let worker = Worker {
                address,
                program: self.program.clone(),
                post: self.post.clone(),
                jobs: jobs.clone(),
                waiting,
                held: VecDeque::new(),
                line: None,
                lines: 0,
                reading: None,
            };
            std::thread::spawn(move || worker.run());
            jobs
        });
        let _ = worker.send(Job::Say(words, token));
        Ok(())
    }
}

/// Whether `speech-dispatcher` is a program on the `PATH`.
fn installed() -> bool {
    (std::env::var_os("PATH").iter())
        .flat_map(std::env::split_paths)
        .any(|folder| folder.join("speech-dispatcher").is_file())
}

/// The longest a speaker being dropped waits for speech-dispatcher to
/// cancel what it was reading.
const CLOSE_WITHIN: Duration = Duration::from_secs(1);

impl Drop for Speaker {
    /// Waits, briefly, for the cancel to be sent: speech-dispatcher goes on
    /// reading a closed connection's messages, and a quitting app may be
    /// gone before the worker would otherwise get to it.
    fn drop(&mut self) {
        if let Some(worker) = self.worker.get() {
            let (closed, waiting) = channel();
            if worker.send(Job::Close(closed)).is_ok() {
                let _ = waiting.recv_timeout(CLOSE_WITHIN);
            }
        }
    }
}

/// Where speech-dispatcher listens: `$SPEECHD_ADDRESS` if it names a Unix
/// socket, and otherwise its usual socket in the user's runtime directory.
/// A network address is refused: the speaker connects only to a Unix
/// socket, and starting speech-dispatcher on one would make a second
/// server beside the one that was asked for.
pub fn address() -> Result<PathBuf, String> {
    address_given(std::env::var("SPEECHD_ADDRESS").ok())
}

/// [`address`], with `$SPEECHD_ADDRESS` as given.
fn address_given(given: Option<String>) -> Result<PathBuf, String> {
    let given = given.filter(|given| !given.is_empty());
    if let Some(path) = (given.as_deref()).and_then(|given| given.strip_prefix("unix_socket:")) {
        return Ok(PathBuf::from(path));
    }
    if given
        .as_deref()
        .is_some_and(|given| given.starts_with("inet_socket"))
    {
        return Err(
            "Reading aloud connects to speech-dispatcher only through a Unix socket, \
                    and SPEECHD_ADDRESS names a network address."
                .into(),
        );
    }
    // Where there is no runtime directory, GLib's fallback, which
    // speech-dispatcher's is: the cache directory. A variable set to
    // nothing counts as not set, as GLib takes it.
    let set = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    let runtime = set("XDG_RUNTIME_DIR")
        .or_else(|| set("XDG_CACHE_HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(set("HOME").unwrap_or_default()).join(".cache"));
    Ok(runtime.join("speech-dispatcher/speechd.sock"))
}

/// `words` as the block of text that follows SPEAK: each line ended by
/// CR LF, a line that begins with a dot given a second one, and a line
/// with a single dot at the end.
pub fn block(words: &str) -> String {
    let mut out = String::with_capacity(words.len() + 8);
    for line in words.lines() {
        if line.starts_with('.') {
            out.push('.');
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    out.push_str(".\r\n");
    out
}

/// A reply's code and the text of each of its lines.
type Reply = (u16, Vec<String>);

/// One connection to speech-dispatcher, numbered so that news from a
/// connection already closed is not taken for this one's.
struct Line {
    stream: UnixStream,
    replies: Receiver<Reply>,
    number: u64,
}

struct Worker {
    address: PathBuf,
    program: PathBuf,
    post: Post,
    /// Where the threads reading each connection send its events.
    jobs: Sender<Job>,
    /// Where the jobs arrive.
    waiting: Receiver<Job>,
    /// Jobs taken off `waiting` to look at, and not yet done.
    held: VecDeque<Job>,
    line: Option<Line>,
    /// How many connections have been made.
    lines: u64,
    /// The id of the message being read, and the token it was read for.
    reading: Option<(String, u64)>,
}

impl Worker {
    fn run(mut self) {
        while let Some(job) = (self.held.pop_front()).or_else(|| self.waiting.recv().ok()) {
            match job {
                Job::Say(words, token) => self.say(words, token),
                Job::Heard(number, code, id) => {
                    let ours = self.line.as_ref().is_some_and(|line| line.number == number)
                        && self
                            .reading
                            .as_ref()
                            .is_some_and(|(reading, _)| *reading == id);
                    match code {
                        702 if ours => self.finished(true),
                        703 if ours => self.finished(false),
                        _ => {}
                    }
                }
                Job::Gone(number) => {
                    if self.line.as_ref().is_some_and(|line| line.number == number) {
                        self.hang_up();
                    }
                }
                Job::Close(closed) => {
                    // Each is asked only of a connection still open, so
                    // that closing never connects.
                    for command in ["CANCEL self\r\n", "QUIT\r\n"] {
                        if self.line.is_some() {
                            self.ask(command);
                        }
                    }
                    self.reading = None;
                    self.hang_up();
                    let _ = closed.send(());
                    return;
                }
            }
        }
    }

    fn say(&mut self, words: Option<String>, token: u64) {
        // A message waits behind the one being read, so that one is
        // cancelled first.
        if self.reading.take().is_some() {
            self.ask("CANCEL self\r\n");
        }
        let Some(words) = words else {
            return;
        };
        if self.line.is_none() {
            self.line = self.connect();
            if self.line.is_none() {
                let why = "Reading aloud stopped, because speech-dispatcher could not be \
                           started or reached.";
                return self.tell(token, Err(why.into()));
            }
        }
        // Connecting can take seconds where speech-dispatcher had to be
        // started. A stop, a newer sentence or the speaker closing asked
        // for meanwhile means this sentence is not to be read at all.
        self.held.extend(self.waiting.try_iter());
        if (self.held.iter()).any(|job| matches!(job, Job::Say(..) | Job::Close(_))) {
            return;
        }
        let id = self
            .ask("SPEAK\r\n")
            .and_then(|_| self.ask(&block(&words)))
            .and_then(|lines| lines.into_iter().next());
        match id {
            Some(id) => self.reading = Some((id, token)),
            None => self.tell(token, Err(String::new())),
        }
    }

    /// The message being read has ended, read or not.
    fn finished(&mut self, read: bool) {
        if let Some((_, token)) = self.reading.take() {
            self.tell(token, if read { Ok(()) } else { Err(String::new()) });
        }
    }

    fn tell(&self, token: u64, read: Result<(), String>) {
        self.post.send(News {
            event: Event::Spoken(token, read),
            target: None,
        });
    }

    /// Sends `text` and waits for its reply, connecting first if need be.
    /// `None` if speech-dispatcher refused it or could not be reached; a
    /// connection that failed is closed.
    fn ask(&mut self, text: &str) -> Option<Vec<String>> {
        if self.line.is_none() {
            self.line = self.connect();
        }
        match exchange(self.line.as_mut()?, text) {
            Some((code, lines)) if (200..300).contains(&code) => Some(lines),
            Some(_) => None,
            None => {
                self.hang_up();
                None
            }
        }
    }

    /// Closes the connection, and says that what it was reading was not read.
    fn hang_up(&mut self) {
        if let Some(line) = self.line.take() {
            let _ = line.stream.shutdown(std::net::Shutdown::Both);
        }
        self.finished(false);
    }

    /// Connects, and starts speech-dispatcher if nothing listens yet, as
    /// speech-dispatcher's own library does. Only a sentence to read
    /// connects, so it is started at most once for each sentence asked for. Then it names the connection and asks to hear when a message
    /// ends or is cancelled.
    fn connect(&mut self) -> Option<Line> {
        let stream = UnixStream::connect(&self.address).ok().or_else(|| {
            if !self.spawn() {
                return None;
            }
            (0..20).find_map(|_| {
                std::thread::sleep(Duration::from_millis(100));
                UnixStream::connect(&self.address).ok()
            })
        })?;
        stream.set_write_timeout(Some(REPLY_WITHIN)).ok()?;
        self.lines += 1;
        let number = self.lines;
        let (replies, waiting) = channel();
        let (heard, jobs) = (stream.try_clone().ok()?, self.jobs.clone());
        std::thread::spawn(move || listen(heard, number, replies, jobs));
        let mut line = Line {
            stream,
            replies: waiting,
            number,
        };
        let user: String = std::env::var("USER")
            .or_else(|_| std::env::var("LOGNAME"))
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        let user = if user.is_empty() { "unknown" } else { &user };
        let name = format!("SET self CLIENT_NAME {user}:moonowl:main\r\n");
        for command in [
            name.as_str(),
            "SET self NOTIFICATION end on\r\n",
            "SET self NOTIFICATION cancel on\r\n",
        ] {
            if !exchange(&mut line, command).is_some_and(|(code, _)| (200..300).contains(&code)) {
                let _ = line.stream.shutdown(std::net::Shutdown::Both);
                return None;
            }
        }
        Some(line)
    }

    /// Starts speech-dispatcher, and answers whether it started, so that
    /// a connection is not waited for when it did not. With `--spawn` it
    /// starts the server and ends; one that has not ended within
    /// [`SPAWN_WITHIN`] is taken not to have started, and is ended, so
    /// that it does not hold up every reading after it.
    fn spawn(&self) -> bool {
        use std::process::{Command, Stdio};
        let started = Command::new(&self.program)
            .arg("--spawn")
            .args(["--communication-method", "unix_socket", "--socket-path"])
            .arg(&self.address)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = started else {
            return false;
        };
        let until = std::time::Instant::now() + SPAWN_WITHIN;
        while std::time::Instant::now() < until {
            match child.try_wait() {
                Ok(Some(status)) => return status.success(),
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(_) => break,
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        false
    }
}

/// Sends `text` on the line and waits for the reply. `None` if it could not
/// be sent or no reply came.
fn exchange(line: &mut Line, text: &str) -> Option<Reply> {
    line.stream.write_all(text.as_bytes()).ok()?;
    line.replies.recv_timeout(REPLY_WITHIN).ok()
}

/// Reads connection `number` until it closes. A reply goes to the command
/// waiting for it, and an event (a code in the 700s) to the worker. Each
/// line is a code and a dash, or a code and a space on a reply's last line.
fn listen(stream: UnixStream, number: u64, replies: Sender<Reply>, jobs: Sender<Job>) {
    let mut lines = Vec::new();
    for text in BufReader::new(stream).lines() {
        let Ok(text) = text else { break };
        let text = text.trim_end_matches('\r');
        let code = text.get(..3).and_then(|code| code.parse::<u16>().ok());
        let (Some(code), Some(&after), Some(rest)) = (code, text.as_bytes().get(3), text.get(4..))
        else {
            break;
        };
        lines.push(rest.to_owned());
        if after != b' ' {
            continue;
        }
        let lines = std::mem::take(&mut lines);
        if (700..800).contains(&code) {
            let id = lines.into_iter().next().unwrap_or_default();
            let _ = jobs.send(Job::Heard(number, code, id));
        } else if replies.send((code, lines)).is_err() {
            break;
        }
    }
    let _ = jobs.send(Job::Gone(number));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::time::Instant;

    /// A speech-dispatcher of our own, which reads what the speaker sends
    /// and answers as the test tells it to.
    struct Fake {
        input: BufReader<UnixStream>,
        output: UnixStream,
    }

    impl Fake {
        /// Listens on a fresh socket, and runs `talk` with the first
        /// connection on a thread.
        fn serve(
            talk: impl FnOnce(Fake) + Send + 'static,
        ) -> (PathBuf, std::thread::JoinHandle<()>) {
            static FAKES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = FAKES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("moonowl-ssip-{}-{n}.sock", std::process::id()));
            let _ = std::fs::remove_file(&path);
            let listener = UnixListener::bind(&path).expect("binds");
            listener.set_nonblocking(true).unwrap();
            let served = path.clone();
            let thread = std::thread::spawn(move || {
                let until = Instant::now() + REPLY_WITHIN;
                let stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(_) if Instant::now() < until => {
                            std::thread::sleep(Duration::from_millis(10))
                        }
                        Err(e) => panic!("nobody connected: {e}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(REPLY_WITHIN)).unwrap();
                // The socket stays while the fake talks, as speech-dispatcher's
                // does, since the speaker refuses a sentence where nothing is
                // there to listen.
                talk(Fake {
                    input: BufReader::new(stream.try_clone().unwrap()),
                    output: stream,
                });
                let _ = std::fs::remove_file(&served);
            });
            (path, thread)
        }

        fn line(&mut self) -> String {
            let mut line = String::new();
            self.input.read_line(&mut line).expect("a line in time");
            line
        }

        /// Reads a command, which must be `command`, and answers `reply`.
        fn expect(&mut self, command: &str, reply: &str) {
            assert_eq!(self.line(), format!("{command}\r\n"));
            self.send(reply);
        }

        fn send(&mut self, text: &str) {
            self.output.write_all(text.as_bytes()).unwrap();
        }

        /// The greeting every connection begins with.
        fn greeted(&mut self) {
            let name = self.line();
            assert!(name.starts_with("SET self CLIENT_NAME "), "{name}");
            assert!(name.ends_with(":moonowl:main\r\n"), "{name}");
            self.send("208 OK CLIENT NAME SET\r\n");
            self.expect(
                "SET self NOTIFICATION end on",
                "219 OK NOTIFICATION SET\r\n",
            );
            self.expect(
                "SET self NOTIFICATION cancel on",
                "219 OK NOTIFICATION SET\r\n",
            );
        }

        /// Reads SPEAK and its block of text, exactly as sent.
        fn spoken(&mut self, id: &str) -> String {
            self.expect("SPEAK", "230 OK RECEIVING DATA\r\n");
            let mut block = String::new();
            loop {
                let line = self.line();
                block.push_str(&line);
                if line == ".\r\n" || line.is_empty() {
                    break;
                }
            }
            self.send(&format!("225-{id}\r\n225 OK MESSAGE QUEUED\r\n"));
            block
        }

        /// The speaker has closed the connection after cancelling.
        fn closed(&mut self) {
            self.expect("CANCEL self", "210 OK CANCELED\r\n");
            self.expect("QUIT", "231 HAPPY HACKING\r\n");
            assert_eq!(self.line(), "", "the connection closes");
        }
    }

    fn answer(post: &Post) -> Event {
        let until = Instant::now() + REPLY_WITHIN;
        loop {
            if let Some(news) = post.take() {
                return news.event;
            }
            assert!(Instant::now() < until, "the speaker never answered");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Where speech-dispatcher can be neither reached nor started, each
    /// sentence asked for says so, and each tries again.
    #[test]
    fn speech_dispatcher_out_of_reach_is_said_every_time() {
        let address =
            std::env::temp_dir().join(format!("moonowl-unreached-{}", std::process::id()));
        // A folder, so that the address exists and nothing can listen there.
        std::fs::create_dir_all(&address).unwrap();
        let post = Post::new();
        // A program that is not there, so that a speech-dispatcher
        // installed on this computer is not started.
        let speaker =
            Speaker::at(address.clone(), post.clone()).starting(address.join("speech-dispatcher"));
        for token in [3, 4] {
            speaker.say(Some("Unheard.".into()), token).unwrap();
            match answer(&post) {
                Event::Spoken(said, Err(why)) => {
                    assert_eq!(said, token);
                    assert!(why.contains("could not be started or reached"), "{why}");
                }
                other => panic!("{other:?}"),
            }
        }
        drop(speaker);
        let _ = std::fs::remove_dir(&address);
    }

    /// A network address in `$SPEECHD_ADDRESS` is refused, and a Unix
    /// socket in it is used.
    #[test]
    fn a_network_address_is_refused() {
        assert!(address_given(Some("inet_socket:127.0.0.1:6560".into())).is_err());
        assert_eq!(
            address_given(Some("unix_socket:/run/speechd.sock".into())),
            Ok(PathBuf::from("/run/speechd.sock"))
        );
    }

    /// A speech-dispatcher that never finishes starting is given up on,
    /// and the sentence says so, rather than holding up every reading.
    #[test]
    fn speech_dispatcher_that_hangs_while_starting_is_given_up_on() {
        use std::os::unix::fs::PermissionsExt;
        let folder = std::env::temp_dir().join(format!("moonowl-hangs-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("speech-dispatcher");
        std::fs::write(&program, "#!/bin/sh\nexec sleep 60\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let post = Post::new();
        let speaker = Speaker::at(folder.clone(), post.clone()).starting(program);
        let began = Instant::now();
        speaker.say(Some("Unheard.".into()), 5).unwrap();
        match answer(&post) {
            Event::Spoken(5, Err(why)) => assert!(why.contains("could not be started"), "{why}"),
            other => panic!("{other:?}"),
        }
        assert!(began.elapsed() < SPAWN_WITHIN + Duration::from_secs(2));
        drop(speaker);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn speech_dispatcher_reads_a_sentence_and_says_when_it_ends() {
        let (path, fake) = Fake::serve(|mut fake| {
            fake.greeted();
            assert_eq!(
                fake.spoken("21"),
                "A line.\r\n..hidden\r\n...two\r\n.\r\n",
                "a line that begins with a dot is given another"
            );
            // Another message's cancellation, and the beginning of ours, are
            // not its end. Were the first taken for it, it would end unread.
            fake.send("703-20\r\n703-3\r\n703 CANCELED\r\n");
            fake.send("701-21\r\n701-3\r\n701 BEGIN\r\n");
            fake.send("702-21\r\n702-3\r\n702 END\r\n");
            fake.closed();
        });
        let post = Post::new();
        let speaker = Speaker::at(path, post.clone());
        speaker
            .say(Some("A line.\n.hidden\n..two".into()), 7)
            .unwrap();
        assert!(matches!(answer(&post), Event::Spoken(7, Ok(()))));
        drop(speaker);
        fake.join().unwrap();
        assert!(post.take().is_none());
    }

    #[test]
    fn speech_dispatcher_is_stopped_for_our_messages_only() {
        let (reading, read) = channel();
        let (path, fake) = Fake::serve(move |mut fake| {
            fake.greeted();
            fake.spoken("4");
            reading.send(()).unwrap();
            fake.expect("CANCEL self", "210 OK CANCELED\r\n");
            fake.send("703-4\r\n703-3\r\n703 CANCELED\r\n");
            fake.spoken("5");
            fake.send("702-5\r\n702-3\r\n702 END\r\n");
            fake.closed();
        });
        let post = Post::new();
        let speaker = Speaker::at(path, post.clone());
        speaker.say(Some("Read.".into()), 1).unwrap();
        read.recv_timeout(REPLY_WITHIN).unwrap();
        speaker.say(None, 0).unwrap();
        speaker.say(Some("Again.".into()), 2).unwrap();
        // The message stopped is not news: the first is the next one's end.
        assert!(matches!(answer(&post), Event::Spoken(2, Ok(()))));
        drop(speaker);
        fake.join().unwrap();
        assert!(post.take().is_none());
    }

    /// A stop asked for while the speaker is still connecting means the
    /// sentence is never sent, so that nothing is read after the stop.
    #[test]
    fn a_stop_while_connecting_reads_nothing() {
        let (greeting, greeted) = channel();
        let (going, go) = channel::<()>();
        let (path, fake) = Fake::serve(move |mut fake| {
            let name = fake.line();
            assert!(name.starts_with("SET self CLIENT_NAME "), "{name}");
            greeting.send(()).unwrap();
            go.recv_timeout(REPLY_WITHIN).unwrap();
            fake.send("208 OK CLIENT NAME SET\r\n");
            fake.expect(
                "SET self NOTIFICATION end on",
                "219 OK NOTIFICATION SET\r\n",
            );
            fake.expect(
                "SET self NOTIFICATION cancel on",
                "219 OK NOTIFICATION SET\r\n",
            );
            // Not SPEAK.
            fake.closed();
        });
        let post = Post::new();
        let speaker = Speaker::at(path, post.clone());
        speaker.say(Some("Unread.".into()), 1).unwrap();
        greeted.recv_timeout(REPLY_WITHIN).unwrap();
        speaker.say(None, 0).unwrap();
        going.send(()).unwrap();
        drop(speaker);
        fake.join().unwrap();
        assert!(post.take().is_none());
    }

    #[test]
    fn speech_dispatcher_refusing_a_sentence_stops_reading() {
        let (path, fake) = Fake::serve(|mut fake| {
            fake.greeted();
            fake.expect("SPEAK", "230 OK RECEIVING DATA\r\n");
            assert_eq!(fake.line(), "Read.\r\n");
            fake.expect(".", "300 ERR INTERNAL\r\n");
            fake.closed();
        });
        let post = Post::new();
        let speaker = Speaker::at(path, post.clone());
        speaker.say(Some("Read.".into()), 5).unwrap();
        assert!(matches!(answer(&post), Event::Spoken(5, Err(_))));
        drop(speaker);
        fake.join().unwrap();
    }
}
