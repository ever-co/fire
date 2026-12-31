// SPDX-License-Identifier: Apache-2.0
//! The stand-in engine (specs F04 §7 and F10 §6): a small program the tests start in place of a
//! real engine. It listens where it is told, answers three routes of its own, and can be told
//! to fail in each way a real engine can — so that every failure of the path test can be made
//! on any machine in a second, with no download and no model.
//!
//! It knows no real engine: its routes, its options and its output are its own inventions. It
//! is **never shipped**: no crate depends on it outside `[dev-dependencies]`, and a release
//! build of `fire` neither builds nor contains it.
//!
//! # Options
//!
//! | Option | What it does |
//! |---|---|
//! | `--port N` | listens on `127.0.0.1`, port `N`; without it the program does not listen. `--port 0`: on a port the system chooses, which the program holds from the moment it is chosen and names in the line [`LISTENING`] |
//! | `--bind-all` | listens on every address instead of the loopback address |
//! | `--sequences N`, `--context N`, `--model PATH` | recorded, and reported by the started route |
//! | `--load-ms N` | how long it loads before it is ready |
//! | `--exit-while-loading CODE` | ends with `CODE` after loading, without becoming ready |
//! | `--print LINE` | writes `LINE` to its output first; may be repeated |
//! | `--never-ready` | loads for ever |
//! | `--never-ready-when A B` | loads for ever when `A` and `B` are the same text: a test hands it the value a configuration gives (`{knob}`) and the one it wants held, so that only that configuration never becomes ready |
//! | `--fail-proof` | is ready, and answers a completion with an error |
//! | `--ignore-stop` | ignores a request to end |
//! | `--no-usage` | its answers on the served routes state no token count — a stream states one
//! |   | only when the request asks for it (`stream_options.include_usage`), as a real engine does |
//! | `--to-the-bound` | a streamed answer is as many tokens as the request's `max_tokens`, and endless without one |
//! | `--ignore-bound` | a streamed answer is endless, whatever the request's `max_tokens` |
//! | `--spawn-child` | starts a child of its own, which idles |
//! | `--flood LINES` | writes `LINES` numbered lines of output |
//! | `--hold ADDRESS` | connects to `ADDRESS`, says who it is, and keeps the connection open. On Linux and macOS `unix:PATH` is a socket's file, which a confined program may still reach. A line written to that connection is answered with the same line, and [`ASKED`] with how many requests to end the program has swallowed |
//! | `--write LABEL PATH` | makes the file `PATH`, and says [`WROTE`] or [`NOT_WRITTEN`] with `LABEL`; may be repeated |
//! | `--read LABEL PATH` | reads the file `PATH`, and says [`READ`] or [`NOT_READ`] with `LABEL`; may be repeated |
//! | `--read-at=LABEL=PATH` | the same, as one value with the path last (see [`READ_AT`]); may be repeated |
//! | `--write-in LABEL FOLDER` | makes the file `LABEL` in `FOLDER`, and says [`WROTE`] or [`NOT_WRITTEN`] with `LABEL`; may be repeated |
//! | `--load-file LABEL FOLDER` | reads the file `LABEL` in `FOLDER` before it listens — `LABEL` may name a file in a folder of it, with forward slashes — and says [`READ`] with `LABEL`; a file it cannot read is [`NOT_READ`] and the end of the program, with [`EXIT_NOT_LOADED`]: an engine handed its model as a folder is ready only once it found every file of it there (spec F10, D-F10-123); may be repeated |
//! | `--settings PATH` | takes the credential every request must present from the settings file `PATH` and from nowhere else, as an engine that reads no key from its environment does: the file's name ends in `.yaml`, and it says [`SETTINGS_KEY`] and then the credential. Any other file is quoted in the output, as a reader of settings quotes what it cannot read, and is the end of the program, with [`EXIT_NOT_LOADED`] |
//! | `--listen-on=ADDRESS:PORT` | the port to listen on, as one value with an address before it (see [`LISTEN_ON`]); the address is not read |
//! | `--ids` | says the user and group it runs as, [`IDS`] then `<uid> <gid>` (Linux, from `/proc/self`), or `unknown` elsewhere |
//! | `--connect LABEL ADDRESS` | opens a TCP connection to `ADDRESS` and closes it, and says [`CONNECTED`] or [`NOT_CONNECTED`] with `LABEL`; may be repeated |
//! | `--idle` | does nothing until it is ended |
//! | `--memory BYTES` | holds that much memory |
//! | `--spin` | keeps one processor busy |
//! | `--lifetime-s N` | ends by itself after `N` seconds, whatever else it was told |
//! | `--build-env PYTHON DEST LOCK CACHE` | stands in for a tool that builds a Python environment (spec F04, D-F04-163): makes `DEST`, with a copy of itself as the interpreter (`Scripts/python.exe` on Windows, `bin/python` elsewhere) and `lib/lock.txt` the bytes of `LOCK`, and `CACHE` with one file; says [`BUILT_ENV`] with `PYTHON`; then does what else it was told |
//! | `--stream-gap-ms N` | on a served route, waits `N` milliseconds between two events of a stream; with `--to-the-bound` or `--ignore-bound`, makes one token every `N` milliseconds on a schedule kept from the first, so that a late wake does not slow the rest |
//! | `--stream-gap-percent P` | makes that gap `P` per cent of `N` milliseconds: a second setting that changes the rate, as a tuning's second knob does (spec F06, A-F06-67) |
//! | `--close-mid-stream` | on a served route, closes after the first event of a stream |
//! | `--close-before-answer` | on a served route, closes without a byte of an answer |
//! | `--silent` | on a served route, takes the request and never answers |
//! | `--echo` | on a served route, answers with the body and the headers it was sent |
//! | `--status N` | on a served route, refuses with status `N` and a body of its own |
//! | `--image-bytes` | on an image route, answers with the image's own bytes rather than JSON |
//! | `--serve-at-root` | answers the served routes at the router's own paths too, without the prefix, where no made-up route does; and a made-up route answers a request of its path below the prefix that is not a stream: an engine whose own checks ask what a client of Fire asks |
//! | `--job-polls N` | a job of [`JOBS_PATH`] says `running` to its first `N` looks, then `done` (default 1) |
//! | `--job-cancels` | a job says `cancelled` instead of `done` after its running polls |
//! | `--job-fails` | a job says `failed` when it is looked at |
//! | `--expect-job-body TEXT` | accept a job only when its body matches this test fixture exactly |
//! | `--job-output-bytes N` | a job's result is `N` bytes (default 1,024) |
//!
//! The **served routes** are every `POST` below [`SERVED_PREFIX`] followed by `/v1/`: the paths
//! a router in front of the stand-in engine forwards to, which are the prefix followed by the
//! router's own. Each answers as its kind of model would (spec F11, D-F11-87), always with three
//! headers a router must not pass on:
//!
//! | Path after the prefix | Answer |
//! |---|---|
//! | `/v1/embeddings` | [`SERVED_EMBEDDING`]; with `--no-usage`, [`SERVED_EMBEDDING_WITHOUT_USAGE`] |
//! | `/v1/rerank` | [`SERVED_RERANK`] |
//! | `/v1/audio/transcriptions`, `/v1/audio/translations` | [`SERVED_TRANSCRIPTION`], three timed segments |
//! | `/v1/audio/speech` | [`served_audio`], a short WAV, as `audio/wav` |
//! | `/v1/images/generations`, `/v1/images/edits` | [`SERVED_IMAGES`]; with `--image-bytes`, [`SERVED_PNG`] as `image/png` |
//! | any other, [`SERVED_CHAT`] and [`SERVED_COMPLETIONS`] among them | [`SERVED_ANSWER`], or a stream of events when the request says `"stream": true` |
//!
//! **A realtime session** (spec F11, D-F11-48) is [`SERVED_REALTIME`] opened as a WebSocket: the
//! program answers `101` with the accept RFC 6455 asks for and the first sub-protocol offered,
//! and refuses an opening that offers an extension (`400`), so that an opening that reaches it
//! proves one was stripped. Then each data frame it receives is answered with a binary message
//! in two fragments whose payload is **the received frame's own bytes**, header and mask
//! included, so a test sees exactly what crossed; a ping comes before the first; a close is
//! answered with a close, and the connection ends.
//!
//! **Jobs** (spec F11, D-F11-47) are the program's own, at [`JOBS_PATH`]: `POST` makes one and
//! answers `{"data":{"id":"…"}}`; `GET …/{id}` answers `{"data":{"state":"running"}}` or
//! `"done"` or `"failed"`. Only a done job names its output at `data.outputs[0].name`.
//! `GET …/{id}/result` or `GET …/{id}/{id}.mp4` answers the output as `video/mp4`, byte `i` being
//! `i % 251`; `POST …/{id}/cancel` answers `{"cancelled":true}`.
//!
//! Two routes answer what is not a completion, for the proofs of engines of other model types
//! (spec F10 §11): [`FORM_ROUTE`] takes a form (`multipart/form-data`) and answers with each
//! part's name and length, and the text of each part that came as a plain field, with no file
//! name, `{"parts":{"<name>":<bytes>},"fields":{"<name>":"<text>"}}` (D-F10-107);
//! [`AUDIO_ROUTE`] answers with [`AUDIO_BYTES`] bytes of `audio/wav`.
//!
//! **It never runs for ever.** Told nothing, it ends by itself after ten minutes with
//! [`EXIT_OUTLIVED`], so that a test that fails to end it leaves nothing behind for long.
//!
//! **A test that starts it itself** starts it with [`Listening::start`]: the program binds a
//! port the system chooses (`--port 0`) and says which on its output, and the test waits for
//! that line — an event, never a pause — and never chooses a port it would have to give up
//! before the program takes it (the race that let two tests share one engine).
//!
//! Anything else is ignored, so a test may hand it any argument array. Two environment
//! variables are read: [`KEY_ENV`], the credential every request must then present, and
//! [`REPORT_ENV`], a file to write the received arguments and environment to — or, when it is
//! [`REPORT_TO_OUTPUT`], its output, for a program confined to its own folder (read back with
//! [`report_in_output`]).
//!
//! The labels of `--write` and `--connect` are what the program says, never the path or the
//! address: what it says is captured through a redactor, which would replace a home folder.
//!
//! # Made-up routes
//!
//! A test that starts this program in place of an engine whose definition it did not write
//! cannot choose the routes that definition asks, nor the arguments it starts the engine
//! with. For that, the program reads one optional file beside itself, [`routes_file`]: the
//! routes to answer besides its own, each with the text to answer with, **as the test wrote
//! them**. This program still knows no engine: a made-up route is a fixture the test states,
//! and the program repeats it.
//!
//! ```text
//! key-env NAME
//! route GET /some/path 200
//! {"a":{{--some-argument}},"b":"{{--another}}"}
//! ```
//!
//! `key-env NAME` names the environment variable that holds the credential, when it is not
//! [`KEY_ENV`]. A `route` line gives the method, the path and the status; the line after it
//! is the body, in which `{{argument}}` stands for the value this program was given after
//! that argument (nothing, when it was given none). A made-up route is answered once the
//! program is ready and the credential was presented, as its own routes are; told to fail
//! its proof, it refuses every made-up route that takes a body.

mod os;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

/// What the program writes on its output once it listens, followed by the port. The line is
/// the event a test waits for (see [`Listening`]).
pub const LISTENING: &str = "standin: listening on port ";

/// The most a test waits for the program to say it listens. A bound on an event, not a pause:
/// the wait ends the moment the line arrives, and a program that ended first ends it too.
pub const LISTEN_WITHIN: Duration = Duration::from_secs(60);

/// What the program says once `--build-env` made its environment, followed by the Python
/// version it was handed.
pub const BUILT_ENV: &str = "standin: built an environment for python ";

/// Where `--build-env` puts the interpreter, inside the environment.
pub const ENV_INTERPRETER: &str = if cfg!(windows) {
    "Scripts/python.exe"
} else {
    "bin/python"
};

/// The exit code of a `--build-env` that could not make its environment.
pub const EXIT_NO_ENV: u8 = 75;

/// `--build-env`: the environment a tool would build, made of a copy of this program as its
/// interpreter and the lock's bytes, with one file in the cache.
fn build_env(dest: &Path, lock: &Path, cache: &Path) -> std::io::Result<()> {
    let interpreter = dest.join(ENV_INTERPRETER);
    if let Some(folder) = interpreter.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::copy(std::env::current_exe()?, &interpreter)?;
    let library = dest.join("lib");
    std::fs::create_dir_all(&library)?;
    std::fs::write(library.join("lock.txt"), std::fs::read(lock)?)?;
    std::fs::create_dir_all(cache)?;
    std::fs::write(
        cache.join("fetched"),
        b"standin
",
    )
}

/// The route that says whether the stand-in engine is ready.
pub const READY_ROUTE: &str = "/standin/ready";
/// The route that answers a completion with [`TOKENS`].
pub const COMPLETE_ROUTE: &str = "/standin/complete";
/// What the stand-in engine puts before a router's own paths.
pub const SERVED_PREFIX: &str = "/standin";
/// Where a router's chat route is served.
pub const SERVED_CHAT: &str = "/standin/v1/chat/completions";
/// Where a router's completions route is served.
pub const SERVED_COMPLETIONS: &str = "/standin/v1/completions";
/// What the stand-in engine says a request used, in every answer of a served route.
pub const SERVED_USAGE: &str = r#"{"prompt_tokens":4,"completion_tokens":3}"#;
/// The whole answer of a served route, byte for byte. It holds numbers a parser that printed
/// them again would change: a router must hand on these bytes and no others.
pub const SERVED_ANSWER: &str = r#"{"text":"one two three","score":0.10000000000000000555,"count":1.0,"big":1e2,"usage":{"prompt_tokens":4,"completion_tokens":3}}"#;

/// The answer of a served route when the program was told to state no token count
/// (`--no-usage`): an engine whose answers carry no `usage`.
pub const SERVED_WITHOUT_USAGE: &str = r#"{"text":"one two three"}"#;
/// The route that takes a form and says each part's name and length, and the text of each
/// plain field (spec F10 §11, D-F10-107).
pub const FORM_ROUTE: &str = "/standin/form";
/// The route that answers with audio (spec F10 §11).
pub const AUDIO_ROUTE: &str = "/standin/audio";
/// How many bytes of `audio/wav` [`AUDIO_ROUTE`] answers with: a header and a little silence.
pub const AUDIO_BYTES: usize = 1044;
/// Where the program's own jobs are made: its submit path. A job's status is this path
/// followed by `/` and its id, and its result and its cancel follow that.
pub const JOBS_PATH: &str = "/standin/jobs";
/// The members of a job's answers, as an adapter's `jobs` reads them.
pub const JOB_ID_AT: &str = "data.id";
/// Where a job's state is, in its status answer.
pub const JOB_STATE_AT: &str = "data.state";

/// Where the program's realtime sessions are opened: the prefix and the router's own path.
pub const SERVED_REALTIME: &str = "/standin/v1/realtime";

/// What the routes of the paths below the prefix that end in `/v1/` begin with.
const SERVED_V1: &str = "/standin/v1/";
/// The answer of the embeddings route: one vector, with numbers a printer would change.
pub const SERVED_EMBEDDING: &str = r#"{"object":"list","data":[{"object":"embedding","index":0,"embedding":[0.10000000000000000555,-2.5e-1,1.0]}],"usage":{"prompt_tokens":4,"total_tokens":4}}"#;
/// The answer of the embeddings route with `--no-usage`: the vector, and no token count.
pub const SERVED_EMBEDDING_WITHOUT_USAGE: &str = r#"{"object":"list","data":[{"object":"embedding","index":0,"embedding":[0.10000000000000000555,-2.5e-1,1.0]}]}"#;
/// The answer of the rerank route.
pub const SERVED_RERANK: &str = r#"{"results":[{"index":1,"relevance_score":0.875},{"index":0,"relevance_score":0.125}],"usage":{"prompt_tokens":4,"total_tokens":4}}"#;
/// The answer of the two transcription routes: the text and three timed segments.
pub const SERVED_TRANSCRIPTION: &str = r#"{"text":"one two three","segments":[{"start":0.0,"end":0.5,"text":"one"},{"start":0.5,"end":1.25,"text":"two"},{"start":1.25,"end":3725.5,"text":"three"}]}"#;
/// The answer of the image routes as JSON: one image as base 64.
pub const SERVED_IMAGES: &str = r#"{"created":1,"data":[{"b64_json":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=="}]}"#;
/// The answer of the image routes with `--image-bytes`: a PNG of one pixel, as its bytes.
pub const SERVED_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

/// The answer of the speech route: a WAV of a thousand silent samples — a sixteenth of a second at
/// 16 kHz, one channel, 16 bits — longer than the least a proof of speech asks.
pub fn served_audio() -> Vec<u8> {
    const SAMPLES: [u8; 2000] = [0; 2000];
    const DATA: u32 = 2000;
    let samples = SAMPLES;
    let mut wav = Vec::with_capacity(44 + samples.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + DATA).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&16_000_u32.to_le_bytes());
    wav.extend_from_slice(&32_000_u32.to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&DATA.to_le_bytes());
    wav.extend_from_slice(&samples);
    wav
}
/// The route that reports what the stand-in engine was started with.
pub const STARTED_ROUTE: &str = "/standin/started";
/// The route on which the stand-in engine ends at once with [`EXIT_CRASHED`], as a crash
/// would end it: so that a test can make an engine die without ending a process itself.
pub const CRASH_ROUTE: &str = "/standin/crash";
/// The option that says which port to listen on. Named here so that a test of another crate
/// can write an argument array for this program without spelling an option itself.
pub const PORT: &str = "--port";
/// What begins the one argument that gives the port after an address, `--listen-on=A:PORT`: for
/// a test of a value handed over as a literal followed by the port.
pub const LISTEN_ON: &str = "--listen-on=";
/// What begins the one argument that names a file to read after its label,
/// `--read-at=LABEL=PATH`: for a test of a path handed over after a literal.
pub const READ_AT: &str = "--read-at=";
/// What follows the program's own path in the name of the file its made-up routes are read
/// from (see [`routes_file`]).
const ROUTES_SUFFIX: &str = ".routes";
/// The environment variable holding the credential every request must present. Absent: the
/// stand-in engine takes no credential.
pub const KEY_ENV: &str = "STANDIN_KEY";
/// What stands before the credential in the file `--settings` names.
pub const SETTINGS_KEY: &str = "api-key: ";
/// The environment variable naming a file to write the received arguments and environment to
/// (read back with [`read_report`]). Absent: nothing is written.
pub const REPORT_ENV: &str = "STANDIN_REPORT";
/// The value of [`REPORT_ENV`] that writes the report to the program's output, a line each
/// beginning with [`REPORT_LINE`], instead of to a file.
pub const REPORT_TO_OUTPUT: &str = "-";
/// What begins each line of a report written to the output.
pub const REPORT_LINE: &str = "standin-report ";
/// What the program says, followed by a label, when it made a file it was told to.
pub const WROTE: &str = "standin: wrote ";
/// What the program says, followed by a label, when it could not make a file.
pub const NOT_WRITTEN: &str = "standin: could not write ";
/// What the program says, followed by a label, when it read a file it was told to.
pub const READ: &str = "standin: read ";
/// What the program says, followed by a label, when it could not read a file.
pub const NOT_READ: &str = "standin: could not read ";
/// What the program says, followed by its user and group ids, when told `--ids` (spec F10,
/// D-F10-112).
pub const IDS: &str = "standin: ids ";
/// What the program says, followed by a label, when a connection it was told to open opened.
pub const CONNECTED: &str = "standin: connected ";
/// What the program says, followed by a label, when a connection could not be opened.
pub const NOT_CONNECTED: &str = "standin: could not connect ";

/// The tokens a completion answers with, always these.
pub const TOKENS: [&str; 3] = ["one", "two", "three"];

/// Exit code: the port it was told is not free.
pub const EXIT_PORT_TAKEN: u8 = 3;
/// Exit code: the system refused to let it ignore a request to end.
pub const EXIT_CANNOT_IGNORE: u8 = 4;
/// Exit code: the report could not be written.
pub const EXIT_NO_REPORT: u8 = 5;
/// Exit code: nothing ended it within its lifetime, so it ended by itself.
pub const EXIT_OUTLIVED: u8 = 6;
/// Exit code: it was asked to crash, on [`CRASH_ROUTE`].
pub const EXIT_CRASHED: u8 = 9;
/// Exit code: a file it was told to load (`--load-file`, `--settings`) could not be read.
pub const EXIT_NOT_LOADED: u8 = 7;

/// How long it lives when it is not told, in seconds.
const LIFETIME_S: u64 = 600;

/// The most of a request's body that is read.
const BODY_MAX: usize = 1 << 20;

/// What the stand-in engine was told. Each switch is one way to fail, on or off: they are
/// independent, so a set of flags is what they are.
#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)]
struct Options {
    port: Option<u16>,
    bind_all: bool,
    sequences: Option<u64>,
    context: Option<u64>,
    model: Option<String>,
    load_ms: u64,
    exit_while_loading: Option<u8>,
    print: Vec<String>,
    never_ready: bool,
    fail_proof: bool,
    ignore_stop: bool,
    spawn_child: bool,
    flood: u64,
    hold: Option<String>,
    write: Vec<(String, String)>,
    write_in: Vec<(String, String)>,
    read: Vec<(String, String)>,
    load: Vec<(String, String)>,
    settings: Option<String>,
    connect: Vec<(String, String)>,
    idle: bool,
    ids: bool,
    memory: usize,
    spin: bool,
    stream_gap_ms: u64,
    stream_gap_percent: Option<u64>,
    close_mid_stream: bool,
    close_before_answer: bool,
    silent: bool,
    echo: bool,
    image_bytes: bool,
    serve_at_root: bool,
    job_polls: Option<u32>,
    job_cancels: bool,
    job_fails: bool,
    expect_job_body: Option<String>,
    job_output_bytes: Option<usize>,
    no_usage: bool,
    to_the_bound: bool,
    ignore_bound: bool,
    status: Option<u16>,
    lifetime_s: Option<u64>,
    build_env: Option<[String; 4]>,
}

impl Options {
    fn parse(arguments: &[String]) -> Self {
        let mut options = Self::default();
        let mut rest = arguments.iter();
        while let Some(argument) = rest.next() {
            match argument.as_str() {
                PORT => options.port = number(rest.next()),
                "--bind-all" => options.bind_all = true,
                "--sequences" => options.sequences = number(rest.next()),
                "--context" => options.context = number(rest.next()),
                "--model" => options.model = rest.next().cloned(),
                "--load-ms" => options.load_ms = number(rest.next()).unwrap_or(0),
                "--exit-while-loading" => options.exit_while_loading = number(rest.next()),
                "--print" => options.print.extend(rest.next().cloned()),
                "--never-ready" => options.never_ready = true,
                // Loads for ever only when the two values are one: a value a test wants held, and the
                // value a configuration gave, so that one configuration of several is held.
                "--never-ready-when" => {
                    let (given, held) = (rest.next(), rest.next());
                    if given.is_some() && given == held {
                        options.never_ready = true;
                    }
                }
                "--fail-proof" => options.fail_proof = true,
                "--ignore-stop" => options.ignore_stop = true,
                "--spawn-child" => options.spawn_child = true,
                "--flood" => options.flood = number(rest.next()).unwrap_or(0),
                "--hold" => options.hold = rest.next().cloned(),
                "--write" => options
                    .write
                    .extend(rest.next().cloned().zip(rest.next().cloned())),
                "--write-in" => options
                    .write_in
                    .extend(rest.next().cloned().zip(rest.next().cloned())),
                "--read" => options
                    .read
                    .extend(rest.next().cloned().zip(rest.next().cloned())),
                "--load-file" => options
                    .load
                    .extend(rest.next().cloned().zip(rest.next().cloned())),
                joined if joined.starts_with(LISTEN_ON) => {
                    options.port = joined.rsplit(':').next().and_then(|port| port.parse().ok());
                }
                joined if joined.starts_with(READ_AT) => {
                    options.read.extend(
                        joined[READ_AT.len()..]
                            .split_once('=')
                            .map(|(label, path)| (label.to_owned(), path.to_owned())),
                    );
                }
                "--settings" => options.settings = rest.next().cloned(),
                "--connect" => options
                    .connect
                    .extend(rest.next().cloned().zip(rest.next().cloned())),
                "--idle" => options.idle = true,
                "--ids" => options.ids = true,
                "--memory" => options.memory = number(rest.next()).unwrap_or(0),
                "--spin" => options.spin = true,
                "--stream-gap-ms" => options.stream_gap_ms = number(rest.next()).unwrap_or(0),
                "--stream-gap-percent" => options.stream_gap_percent = number(rest.next()),
                "--close-mid-stream" => options.close_mid_stream = true,
                "--close-before-answer" => options.close_before_answer = true,
                "--silent" => options.silent = true,
                "--no-usage" => options.no_usage = true,
                "--to-the-bound" => options.to_the_bound = true,
                "--ignore-bound" => options.ignore_bound = true,
                "--echo" => options.echo = true,
                "--image-bytes" => options.image_bytes = true,
                "--serve-at-root" => options.serve_at_root = true,
                "--job-polls" => options.job_polls = number(rest.next()),
                "--job-cancels" => options.job_cancels = true,
                "--job-fails" => options.job_fails = true,
                "--expect-job-body" => options.expect_job_body = rest.next().cloned(),
                "--job-output-bytes" => options.job_output_bytes = number(rest.next()),
                "--status" => options.status = number(rest.next()),
                "--lifetime-s" => options.lifetime_s = number(rest.next()),
                "--build-env" => {
                    let mut four = || rest.next().cloned().unwrap_or_default();
                    options.build_env = Some([four(), four(), four(), four()]);
                }
                // Anything else is somebody's test of the argument array.
                _ => {}
            }
        }
        options
    }
}

/// The line `--ids` says: the user and group this process runs as, which `/proc/self` is owned
/// by on Linux; `unknown` elsewhere.
fn ids() -> String {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(own) = std::fs::metadata("/proc/self") {
            return format!("{IDS}{} {}", own.uid(), own.gid());
        }
    }
    format!("{IDS}unknown")
}

fn number<T: std::str::FromStr>(value: Option<&String>) -> Option<T> {
    value.and_then(|text| text.parse().ok())
}

/// One line to the program's output.
fn say(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// The stand-in engine itself: does what `arguments` say and returns the program's exit code.
pub fn run(arguments: &[String]) -> ExitCode {
    let options = Options::parse(arguments);
    let lifetime = Duration::from_secs(options.lifetime_s.unwrap_or(LIFETIME_S));
    std::thread::spawn(move || {
        std::thread::sleep(lifetime);
        std::process::exit(i32::from(EXIT_OUTLIVED));
    });
    if let Some(path) = std::env::var_os(REPORT_ENV) {
        if path == REPORT_TO_OUTPUT {
            for line in report_text(arguments).lines() {
                say(&format!("{REPORT_LINE}{line}"));
            }
        } else if write_report(Path::new(&path), arguments).is_err() {
            return ExitCode::from(EXIT_NO_REPORT);
        }
    }
    if let Some([python, dest, lock, cache]) = &options.build_env {
        match build_env(Path::new(dest), Path::new(lock), Path::new(cache)) {
            Ok(()) => say(&format!("{BUILT_ENV}{python}")),
            Err(error) => {
                say(&format!("standin: no environment: {error}"));
                return ExitCode::from(EXIT_NO_ENV);
            }
        }
    }
    if options.ignore_stop && !os::ignore_stop() {
        return ExitCode::from(EXIT_CANNOT_IGNORE);
    }
    for line in &options.print {
        say(line);
    }
    if options.ids {
        say(&ids());
    }
    for (label, path) in &options.write {
        match std::fs::write(path, b"standin\n") {
            Ok(()) => say(&format!("{WROTE}{label}")),
            Err(_) => say(&format!("{NOT_WRITTEN}{label}")),
        }
    }
    for (label, folder) in &options.write_in {
        match std::fs::write(std::path::Path::new(folder).join(label), b"standin\n") {
            Ok(()) => say(&format!("{WROTE}{label}")),
            Err(_) => say(&format!("{NOT_WRITTEN}{label}")),
        }
    }
    for (label, path) in &options.read {
        match std::fs::read(path) {
            Ok(_) => say(&format!("{READ}{label}")),
            Err(_) => say(&format!("{NOT_READ}{label}")),
        }
    }
    // A model handed over as a folder: each file is found under it by its name, or the
    // program ends before it listens, as an engine that cannot load its model does.
    for (label, folder) in &options.load {
        let mut path = PathBuf::from(folder);
        path.extend(label.split('/'));
        if std::fs::read(&path).is_ok() {
            say(&format!("{READ}{label}"));
        } else {
            say(&format!("{NOT_READ}{label}"));
            return ExitCode::from(EXIT_NOT_LOADED);
        }
    }
    for (label, address) in &options.connect {
        let opened = address
            .parse::<SocketAddr>()
            .ok()
            .and_then(|address| TcpStream::connect_timeout(&address, Duration::from_secs(10)).ok());
        match opened {
            Some(_) => say(&format!("{CONNECTED}{label}")),
            None => say(&format!("{NOT_CONNECTED}{label}")),
        }
    }
    let role = if options.idle { "child" } else { "engine" };
    let _held = options.hold.as_deref().and_then(|to| hold(to, role));
    let _child = options.spawn_child.then(|| spawn_child(&options));
    flood(options.flood);
    let _memory = hold_memory(options.memory);
    if options.spin {
        std::thread::spawn(|| {
            loop {
                std::hint::spin_loop();
            }
        });
    }
    if let Some(code) = options.exit_while_loading {
        std::thread::sleep(Duration::from_millis(options.load_ms));
        return ExitCode::from(code);
    }
    match options.port {
        Some(port) => serve(&options, port, arguments),
        None if options.idle || options.never_ready => loop {
            std::thread::sleep(Duration::from_secs(3600));
        },
        None => ExitCode::SUCCESS,
    }
}

/// What a test writes to the connection of `--hold` to be told how many requests to end this
/// program has swallowed (`--ignore-stop`): it is answered `asked N`. Any other line is answered
/// with the line itself, which says the program is there and runs.
pub const ASKED: &str = "asked";

/// Answers each line written to the held connection `stream`, for as long as the program lives
/// and the other end is there.
fn answer_held(stream: impl Read + Write + Send + 'static) {
    std::thread::spawn(move || {
        let mut held = BufReader::new(stream);
        loop {
            let mut line = String::new();
            if !matches!(held.read_line(&mut line), Ok(read) if read > 0) {
                return;
            }
            let line = line.trim_end();
            let said = if line == ASKED {
                format!("{ASKED} {}", os::swallowed())
            } else {
                line.to_owned()
            };
            if writeln!(held.get_mut(), "{said}").is_err() {
                return;
            }
        }
    });
}

/// A connection this program keeps open for as long as it lives.
enum Held {
    Tcp(#[allow(dead_code)] TcpStream),
    #[cfg(unix)]
    Unix(#[allow(dead_code)] std::os::unix::net::UnixStream),
}

/// Connects to a listener of the test and keeps the connection open for as long as this
/// process lives: the test sees the process end as the connection closing, and never has to
/// look a process up. `unix:PATH` is a socket's file (Linux, macOS): a program kept off the
/// network may still reach one.
fn hold(to: &str, role: &str) -> Option<Held> {
    #[cfg(unix)]
    if let Some(path) = to.strip_prefix("unix:") {
        let mut stream = std::os::unix::net::UnixStream::connect(path).ok()?;
        writeln!(stream, "{role} {}", std::process::id()).ok()?;
        answer_held(stream.try_clone().ok()?);
        return Some(Held::Unix(stream));
    }
    let mut stream = TcpStream::connect(to).ok()?;
    writeln!(stream, "{role} {}", std::process::id()).ok()?;
    answer_held(stream.try_clone().ok()?);
    Some(Held::Tcp(stream))
}

/// Starts a child of this program that idles, holding the same connection target.
fn spawn_child(options: &Options) -> Option<std::process::Child> {
    let mut command = Command::new(std::env::current_exe().ok()?);
    // The child writes no report of its own: the one a test reads is the engine's.
    command
        .arg("--idle")
        .stdin(Stdio::null())
        .env_remove(REPORT_ENV);
    if let Some(to) = &options.hold {
        command.arg("--hold").arg(to);
    }
    if options.ignore_stop {
        command.arg("--ignore-stop");
    }
    if let Some(lifetime) = options.lifetime_s {
        command.arg("--lifetime-s").arg(lifetime.to_string());
    }
    command.spawn().ok()
}

fn flood(lines: u64) {
    if lines == 0 {
        return;
    }
    let mut out = BufWriter::new(std::io::stdout().lock());
    for line in 0..lines {
        let _ = writeln!(out, "standin line {line:08} {}", "x".repeat(40));
    }
    let _ = out.flush();
}

fn hold_memory(bytes: usize) -> Vec<u8> {
    let mut memory = vec![0_u8; bytes];
    // Written to, a page at a time, so that the system really gives the memory.
    for byte in memory.iter_mut().step_by(4096) {
        *byte = 1;
    }
    std::hint::black_box(memory)
}

/// The file a stand-in engine at `program` reads its made-up routes from: the program's own
/// path with `.routes` after it. A test writes it beside the program; without it the program
/// answers its own routes only.
pub fn routes_file(program: &Path) -> PathBuf {
    let mut name = program.as_os_str().to_owned();
    name.push(ROUTES_SUFFIX);
    PathBuf::from(name)
}

/// One made-up route: what a test told this program to answer.
struct MadeUp {
    method: String,
    path: String,
    status: u16,
    body: String,
}

/// The made-up routes of this run, and the variable that holds the credential when the test
/// names another than [`KEY_ENV`].
#[derive(Default)]
struct MadeUpRoutes {
    key_env: Option<String>,
    routes: Vec<MadeUp>,
}

impl MadeUpRoutes {
    /// Reads the file beside this program, when there is one. A line this does not
    /// understand is left out: a test that wrote one sees a route that is not answered.
    fn read() -> Self {
        let mut found = Self::default();
        let Some(text) = std::env::current_exe()
            .ok()
            .and_then(|program| std::fs::read_to_string(routes_file(&program)).ok())
        else {
            return found;
        };
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            let mut words = line.split_whitespace();
            match (words.next(), words.next(), words.next(), words.next()) {
                (Some("key-env"), Some(name), None, None) => found.key_env = Some(name.to_owned()),
                (Some("route"), Some(method), Some(path), Some(status)) => {
                    if let (Ok(status), Some(body)) = (status.parse(), lines.next()) {
                        found.routes.push(MadeUp {
                            method: method.to_owned(),
                            path: path.to_owned(),
                            status,
                            body: body.to_owned(),
                        });
                    }
                }
                _ => {}
            }
        }
        found
    }
}

/// A made-up body with every `{{argument}}` replaced by the value this program was given
/// after that argument, and by nothing when it was given none.
fn filled(body: &str, arguments: &[String]) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some((before, after)) = rest.split_once("{{") {
        out.push_str(before);
        let Some((name, after)) = after.split_once("}}") else {
            out.push_str("{{");
            rest = after;
            continue;
        };
        let given = arguments
            .iter()
            .position(|argument| argument == name)
            .and_then(|at| arguments.get(at + 1));
        out.push_str(given.map_or("", String::as_str));
        rest = after;
    }
    out.push_str(rest);
    out
}

/// What a request is answered from.
struct Serving<'run> {
    options: &'run Options,
    arguments: &'run [String],
    port: u16,
    ready_at: Instant,
    key: Option<String>,
    made_up: MadeUpRoutes,
    /// Each job made, with how often its status was asked.
    jobs: std::sync::Mutex<BTreeMap<String, u32>>,
}

/// The credential the settings file at `path` holds, or the words a reader of settings would
/// refuse it with.
fn key_in_settings(path: &str) -> Result<String, String> {
    let ending = std::path::Path::new(path).extension();
    if ending.is_none_or(|ending| ending != "yaml") {
        return Err("its name does not end in .yaml".to_owned());
    }
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    text.strip_prefix(SETTINGS_KEY)
        .map(str::to_owned)
        .ok_or_else(|| format!("no key in: {text}"))
}

fn serve(options: &Options, port: u16, arguments: &[String]) -> ExitCode {
    let from_settings = match options.settings.as_deref().map(key_in_settings) {
        Some(Err(why)) => {
            say(&format!("{NOT_READ}settings: {why}"));
            return ExitCode::from(EXIT_NOT_LOADED);
        }
        Some(Ok(key)) => Some(key),
        None => None,
    };
    let address = if options.bind_all {
        Ipv4Addr::UNSPECIFIED
    } else {
        Ipv4Addr::LOCALHOST
    };
    let listener = match TcpListener::bind(SocketAddr::from((address, port))) {
        Ok(listener) => listener,
        Err(error) => {
            say(&format!("standin: the port is not free ({error})"));
            return ExitCode::from(EXIT_PORT_TAKEN);
        }
    };
    // The port it holds: the one it was told, or the one the system chose for `--port 0`.
    let port = listener.local_addr().map_or(port, |bound| bound.port());
    let made_up = MadeUpRoutes::read();
    let serving = Serving {
        options,
        arguments,
        port,
        ready_at: Instant::now() + Duration::from_millis(options.load_ms),
        key: from_settings
            .or_else(|| std::env::var(KEY_ENV).ok())
            .or_else(|| {
                made_up
                    .key_env
                    .as_deref()
                    .and_then(|name| std::env::var(name).ok())
            }),
        made_up,
        jobs: std::sync::Mutex::new(BTreeMap::new()),
    };
    say(&format!("{LISTENING}{port}"));
    // Each request on a thread of its own, so that one that is slow, or never answered, does
    // not keep the next from being taken: a router's bound on requests in flight is the
    // router's to keep, and a test of it needs an engine that would take more.
    let serving = &serving;
    std::thread::scope(|scope| {
        for stream in listener.incoming().flatten() {
            scope.spawn(move || {
                let _ = answer(&stream, serving);
            });
        }
    });
    ExitCode::SUCCESS
}

fn answer(stream: &TcpStream, serving: &Serving<'_>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let mut words = first.split_whitespace();
    let (Some(method), Some(path)) = (words.next(), words.next()) else {
        return Ok(());
    };
    let mut length = 0_usize;
    let mut authorised = serving.key.is_none();
    let mut headers: Vec<(String, String)> = Vec::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 {
            return Ok(());
        }
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let Some((name, value)) = header.split_once(':') else {
            continue;
        };
        let value = value.trim();
        headers.push((name.to_ascii_lowercase(), value.to_owned()));
        if name.eq_ignore_ascii_case("content-length") {
            length = value.parse().unwrap_or(0);
        } else if name.eq_ignore_ascii_case("authorization") {
            authorised = serving
                .key
                .as_deref()
                .is_none_or(|key| value.strip_prefix("Bearer ") == Some(key));
        }
    }
    let mut body = vec![0_u8; length.min(BODY_MAX)];
    reader.read_exact(&mut body)?;
    // With `--serve-at-root`, a request below the prefix that is not a stream is answered by a
    // made-up route of its path as well: the engine's own check and a client's request through
    // a router are one route.
    let streamed = String::from_utf8_lossy(&body)
        .replace(' ', "")
        .contains(r#""stream":true"#);
    let unprefixed = path
        .strip_prefix(SERVED_PREFIX)
        .filter(|_| serving.options.serve_at_root && !streamed);
    if let Some(made_up) = serving.made_up.routes.iter().find(|route| {
        route.method == method && (route.path == path || Some(route.path.as_str()) == unprefixed)
    }) {
        // As its own routes: the credential first, then whether it is ready; and a route
        // that takes a body is refused when the program was told to fail its proof.
        let ready = !serving.options.never_ready && Instant::now() >= serving.ready_at;
        let (status, text) = if !authorised {
            (
                "401 Unauthorized".to_owned(),
                r#"{"error":"no credential"}"#.to_owned(),
            )
        } else if !ready {
            (
                "503 Service Unavailable".to_owned(),
                r#"{"ready":false}"#.to_owned(),
            )
        } else if serving.options.fail_proof && !body.is_empty() {
            (
                "500 Internal Server Error".to_owned(),
                r#"{"error":"told to fail its proof"}"#.to_owned(),
            )
        } else {
            (
                format!("{} Made-up", made_up.status),
                filled(&made_up.body, serving.arguments),
            )
        };
        let mut out = stream;
        write!(
            out,
            "HTTP/1.1 {status}\r\ncontent-type: {JSON}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
            text.len()
        )?;
        return out.flush();
    }
    // A made-up route answered first; the served routes below the prefix, and with
    // `--serve-at-root` at the router's own paths too.
    let at_root =
        serving.options.serve_at_root && path.starts_with(&SERVED_V1[SERVED_PREFIX.len()..]);
    if method == "POST" && (path.starts_with(SERVED_V1) || at_root) {
        return served(stream, serving, path, &headers, &body, authorised);
    }
    if path.starts_with(JOBS_PATH) {
        return job(stream, serving, method, path, authorised, &body);
    }
    if method == "GET" && path.split('?').next() == Some(SERVED_REALTIME) {
        return realtime(stream, &headers, authorised);
    }
    if method == "POST" && (path == FORM_ROUTE || path == AUDIO_ROUTE) {
        return of_another_kind(stream, path, &headers, &body, authorised);
    }
    let body = String::from_utf8_lossy(&body);

    let (status, kind, text) = route(serving, method, path, &body, authorised);
    let mut out = stream;
    write!(
        out,
        "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
        text.len()
    )?;
    out.flush()
}

const JSON: &str = "application/json";

/// A realtime session (see the module's notes).
fn realtime(
    stream: &TcpStream,
    headers: &[(String, String)],
    authorised: bool,
) -> std::io::Result<()> {
    let mut out = stream;
    let header = |name: &str| {
        headers
            .iter()
            .find(|(found, _)| found == name)
            .map(|(_, value)| value.as_str())
    };
    let refuse = |out: &mut &TcpStream, status: &str| {
        write!(
            out,
            "HTTP/1.1 {status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        )?;
        out.flush()
    };
    if !authorised {
        return refuse(&mut out, "401 Unauthorized");
    }
    let (Some(key), None) = (
        header("sec-websocket-key"),
        header("sec-websocket-extensions"),
    ) else {
        return refuse(&mut out, "400 Bad Request");
    };
    let mut head = format!(
        "HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nconnection: Upgrade\r\nsec-websocket-accept: {}\r\n",
        accept_key(key)
    );
    if let Some(protocol) =
        header("sec-websocket-protocol").and_then(|offer| offer.split(',').next())
    {
        let _ = write!(head, "sec-websocket-protocol: {}\r\n", protocol.trim());
    }
    head.push_str("\r\n");
    out.write_all(head.as_bytes())?;
    out.flush()?;
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    let mut reader = stream;
    let mut pinged = false;
    loop {
        // One whole frame of the client's: its header, then its masked payload.
        let mut start = [0_u8; 2];
        if reader.read_exact(&mut start).is_err() {
            return Ok(());
        }
        let mut frame = start.to_vec();
        let length = match start[1] & 0x7F {
            126 => {
                let mut more = [0_u8; 2];
                reader.read_exact(&mut more)?;
                frame.extend_from_slice(&more);
                usize::from(u16::from_be_bytes(more))
            }
            127 => {
                let mut more = [0_u8; 8];
                reader.read_exact(&mut more)?;
                frame.extend_from_slice(&more);
                usize::try_from(u64::from_be_bytes(more)).unwrap_or(usize::MAX)
            }
            short => usize::from(short),
        };
        let masked = start[1] & 0x80 != 0;
        let mut rest = vec![0_u8; length.min(BODY_MAX) + if masked { 4 } else { 0 }];
        reader.read_exact(&mut rest)?;
        frame.extend_from_slice(&rest);
        if start[0] & 0x0F == 0x8 {
            // A close is answered with a close, unmasked, and the session ends.
            out.write_all(&[0x88, 2, 0x03, 0xE8])?;
            return out.flush();
        }
        if !pinged {
            out.write_all(&[0x89, 0])?;
            pinged = true;
        }
        // The frame's own bytes, back as a binary message in two fragments.
        let half = frame.len() / 2;
        for (opcode, part) in [(0x02_u8, &frame[..half]), (0x80, &frame[half..])] {
            let mut echo = vec![opcode];
            if part.len() < 126 {
                #[allow(clippy::cast_possible_truncation)]
                echo.push(part.len() as u8);
            } else {
                echo.push(126);
                #[allow(clippy::cast_possible_truncation)]
                echo.extend_from_slice(&(part.len() as u16).to_be_bytes());
            }
            echo.extend_from_slice(part);
            out.write_all(&echo)?;
        }
        out.flush()?;
    }
}

/// The `Sec-WebSocket-Accept` that answers `key` (RFC 6455 §4.2.2). The program's own, written
/// apart from Fire's so that a test of the one is not a test of the other with itself.
fn accept_key(key: &str) -> String {
    base64(&sha1(
        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    ))
}

/// Standard base 64 with padding (RFC 4648 §4).
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let word = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for at in 0..4 {
            if at <= chunk.len() {
                out.push(char::from(ALPHABET[(word >> (18 - 6 * at) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// SHA-1 (FIPS 180-4), for the one use RFC 6455 makes of it: the accept key, which is no
/// secret and needs no strength.
// The names are the specification's own: a to e are its working variables.
#[allow(clippy::many_single_char_names)]
fn sha1(message: &[u8]) -> [u8; 20] {
    let mut state: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let mut padded = message.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&((message.len() as u64) * 8).to_be_bytes());
    for block in padded.chunks(64) {
        let mut words = [0_u32; 80];
        for (at, word) in block.chunks(4).enumerate() {
            words[at] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for at in 16..80 {
            words[at] =
                (words[at - 3] ^ words[at - 8] ^ words[at - 14] ^ words[at - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        for (at, word) in words.iter().enumerate() {
            let (f, k) = match at {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = next;
        }
        for (held, add) in state.iter_mut().zip([a, b, c, d, e]) {
            *held = held.wrapping_add(add);
        }
    }
    let mut out = [0_u8; 20];
    for (at, word) in state.iter().enumerate() {
        out[at * 4..at * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// The two routes of answers that are not a completion (spec F10 §11): a form's parts, and
/// audio. Asked without the credential, the audio route is refused as every route is.
fn of_another_kind(
    stream: &TcpStream,
    path: &str,
    headers: &[(String, String)],
    body: &[u8],
    authorised: bool,
) -> std::io::Result<()> {
    if path == FORM_ROUTE {
        let (status, text) = if authorised {
            form_parts(headers, body).map_or_else(
                || {
                    (
                        "415 Unsupported Media Type",
                        r#"{"error":"not a form"}"#.to_owned(),
                    )
                },
                |parts| ("200 OK", parts),
            )
        } else {
            (
                "401 Unauthorized",
                r#"{"error":"no credential"}"#.to_owned(),
            )
        };
        let mut out = stream;
        write!(
            out,
            "HTTP/1.1 {status}\r\ncontent-type: {JSON}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
            text.len()
        )?;
        return out.flush();
    }
    if authorised {
        let mut wav = Vec::with_capacity(AUDIO_BYTES);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&u32::try_from(AUDIO_BYTES - 8).unwrap_or(0).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&[16, 0, 0, 0, 1, 0, 1, 0]);
        wav.extend_from_slice(&16_000_u32.to_le_bytes());
        wav.extend_from_slice(&32_000_u32.to_le_bytes());
        wav.extend_from_slice(&[2, 0, 16, 0]);
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&u32::try_from(AUDIO_BYTES - 44).unwrap_or(0).to_le_bytes());
        wav.resize(AUDIO_BYTES, 0);
        let mut out = stream;
        write!(
            out,
            "HTTP/1.1 200 OK\r\ncontent-type: audio/wav\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            wav.len()
        )?;
        out.write_all(&wav)?;
        return out.flush();
    }
    let text = r#"{"error":"no credential"}"#;
    let mut out = stream;
    write!(
        out,
        "HTTP/1.1 401 Unauthorized\r\ncontent-type: {JSON}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
        text.len()
    )?;
    out.flush()
}

/// The parts of a form, as `{"parts":{"<name>":<bytes>},"fields":{"<name>":"<text>"}}`: every
/// part's length, and the text of every part that came as a plain field — no file name — and is
/// UTF-8, so that a test sees what arrived byte for byte. `None`: the body is not a form with a
/// boundary.
fn form_parts(headers: &[(String, String)], body: &[u8]) -> Option<String> {
    let kind = headers
        .iter()
        .find(|(name, _)| name == "content-type")
        .map(|(_, value)| value.as_str())?;
    let (media, rest) = kind.split_once(';')?;
    if !media.trim().eq_ignore_ascii_case("multipart/form-data") {
        return None;
    }
    let boundary = rest
        .split(';')
        .find_map(|parameter| parameter.trim().strip_prefix("boundary="))?
        .trim_matches('"');
    let delimiter = format!("--{boundary}").into_bytes();
    let mut parts = BTreeMap::new();
    let mut fields = BTreeMap::new();
    let mut at = find(body, &delimiter, 0)?;
    loop {
        at += delimiter.len();
        if body.get(at..at + 2) == Some(b"--") {
            break;
        }
        let head_end = find(body, b"\r\n\r\n", at)?;
        let head = String::from_utf8_lossy(&body[at..head_end]);
        let name = head
            .split("name=\"")
            .nth(1)
            .and_then(|after| after.split('"').next())?
            .to_owned();
        let start = head_end + 4;
        let next = find(body, &delimiter, start)?;
        // The part ends with the line break before the next delimiter.
        let end = next.saturating_sub(2).max(start);
        if !head.contains("filename=")
            && let Ok(field) = std::str::from_utf8(&body[start..end])
        {
            fields.insert(name.clone(), json_string(field));
        }
        parts.insert(name, end - start);
        at = next;
    }
    let mut text = String::from(r#"{"parts":{"#);
    for (index, (name, bytes)) in parts.iter().enumerate() {
        if index > 0 {
            text.push(',');
        }
        let _ = write!(text, "\"{name}\":{bytes}");
    }
    text.push_str(r#"},"fields":{"#);
    for (index, (name, field)) in fields.iter().enumerate() {
        if index > 0 {
            text.push(',');
        }
        let _ = write!(text, "\"{name}\":{field}");
    }
    text.push_str("}}");
    Some(text)
}

/// Where `needle` first occurs in `haystack` at or after `from`.
fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|found| found + from)
}

/// The fixture repeats bytes 0 through 250. A job tag overwrites the prefix without
/// extending a short response, so equal-sized downloads can still be told apart.
fn job_output(length: usize, tag: &[u8]) -> Vec<u8> {
    let mut bytes: Vec<u8> = (0..=250).cycle().take(length).collect();
    for (byte, marker) in bytes.iter_mut().zip(tag) {
        *byte = *marker;
    }
    bytes
}

/// The program's own jobs (see the module's notes).
fn job(
    stream: &TcpStream,
    serving: &Serving<'_>,
    method: &str,
    path: &str,
    authorised: bool,
    submitted: &[u8],
) -> std::io::Result<()> {
    let mut out = stream;
    let answer = |out: &mut &TcpStream, status: &str, kind: &str, body: &[u8]| {
        write!(
            out,
            "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        )?;
        out.write_all(body)?;
        out.flush()
    };
    if !authorised {
        return answer(
            &mut out,
            "401 Unauthorized",
            JSON,
            br#"{"error":"no credential"}"#,
        );
    }
    let rest = path.strip_prefix(JOBS_PATH).unwrap_or_default();
    let output = |out: &mut &TcpStream, tag: &[u8]| {
        let length = serving.options.job_output_bytes.unwrap_or(1024);
        let bytes = job_output(length, tag);
        answer(out, "200 OK", "video/mp4", &bytes)
    };
    let mut jobs = serving
        .jobs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // Distinguish same-size downloads from different jobs in the query fixture.
    if method == "GET"
        && let Some(id) = rest
            .strip_prefix("/download?filename=")
            .and_then(|name| name.strip_suffix(".mp4"))
        && jobs.contains_key(id)
    {
        return output(&mut out, id.as_bytes());
    }
    match (
        method,
        rest.trim_start_matches('/')
            .split('/')
            .collect::<Vec<_>>()
            .as_slice(),
    ) {
        ("POST", [""]) => {
            if serving
                .options
                .expect_job_body
                .as_deref()
                .is_some_and(|expected| submitted != expected.as_bytes())
            {
                return answer(
                    &mut out,
                    "400 Bad Request",
                    JSON,
                    br#"{"error":"unexpected job body"}"#,
                );
            }
            let id = format!("j{}", jobs.len() + 1);
            jobs.insert(id.clone(), 0);
            let body = format!(r#"{{"data":{{"id":"{id}"}}}}"#);
            answer(&mut out, "200 OK", JSON, body.as_bytes())
        }
        ("GET", [id]) if jobs.contains_key(*id) => {
            let asked = jobs.entry((*id).to_owned()).or_default();
            *asked += 1;
            let state = if serving.options.job_fails {
                "failed"
            } else if *asked <= serving.options.job_polls.unwrap_or(1) {
                "running"
            } else if serving.options.job_cancels {
                "cancelled"
            } else {
                "done"
            };
            let outputs = if state == "done" {
                format!(r#","outputs":[{{"name":"{id}.mp4"}}]"#)
            } else {
                String::new()
            };
            let body = format!(r#"{{"data":{{"id":"{id}","state":"{state}","code":1{outputs}}}}}"#);
            answer(&mut out, "200 OK", JSON, body.as_bytes())
        }
        ("GET", [id, name])
            if jobs.contains_key(*id) && (*name == "result" || *name == format!("{id}.mp4")) =>
        {
            output(&mut out, &[])
        }
        ("POST", [id, "cancel"]) if jobs.contains_key(*id) => {
            answer(&mut out, "200 OK", JSON, br#"{"cancelled":true}"#)
        }
        _ => answer(
            &mut out,
            "404 Not Found",
            JSON,
            br#"{"error":"no such job"}"#,
        ),
    }
}

/// The headers every answer of the served routes carries, which a router in front of an
/// engine must not pass on: a permission for other origins, a cookie, and a server's name.
const NOT_TO_BE_PASSED_ON: &str =
    "access-control-allow-origin: *\r\nset-cookie: standin=1\r\nserver: standin\r\n";

/// The routes a router in front of the stand-in engine forwards to: a prefix of its own and
/// then the router's own paths.
// One switch after another, in the order a real engine meets them: split up, the order would
// be in pieces.
#[allow(clippy::too_many_lines)]
fn served(
    stream: &TcpStream,
    serving: &Serving<'_>,
    path: &str,
    headers: &[(String, String)],
    body: &[u8],
    authorised: bool,
) -> std::io::Result<()> {
    let options = serving.options;
    let mut out = stream;
    let whole = |out: &mut &TcpStream, status: &str, text: &str| {
        write!(
            out,
            "HTTP/1.1 {status}\r\ncontent-type: {JSON}\r\n{NOT_TO_BE_PASSED_ON}content-length: {}\r\nconnection: close\r\n\r\n{text}",
            text.len()
        )?;
        out.flush()
    };
    if options.close_before_answer {
        return Ok(());
    }
    if options.silent {
        std::thread::sleep(Duration::from_secs(
            options.lifetime_s.unwrap_or(LIFETIME_S),
        ));
        return Ok(());
    }
    if !authorised {
        return whole(&mut out, "401 Unauthorized", r#"{"error":"no credential"}"#);
    }
    if let Some(status) = options.status {
        // A refusal of the engine's own, with a number written as no printer would write it.
        let text = r#"{"error":"the stand-in engine was told to refuse","limit":4096.0}"#;
        return whole(&mut out, &format!("{status} Told"), text);
    }
    if options.echo {
        let mut received = String::new();
        for (name, value) in headers {
            let _ = write!(received, "{}:{},", json_string(name), json_string(value));
        }
        let text = format!(
            r#"{{"body_hex":"{}","headers":{{{}}}}}"#,
            hex(body),
            received.trim_end_matches(',')
        );
        return whole(&mut out, "200 OK", &text);
    }
    // Each kind of model's own answer (spec F11, D-F11-87).
    let bytes = |out: &mut &TcpStream, kind: &str, bytes: &[u8]| {
        write!(
            out,
            "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\n{NOT_TO_BE_PASSED_ON}content-length: {}\r\nconnection: close\r\n\r\n",
            bytes.len()
        )?;
        out.write_all(bytes)?;
        out.flush()
    };
    match path.strip_prefix(SERVED_PREFIX).unwrap_or(path) {
        // An engine that states no count (`--no-usage`): the same answer without its `usage`.
        "/v1/embeddings" if options.no_usage => {
            return whole(&mut out, "200 OK", SERVED_EMBEDDING_WITHOUT_USAGE);
        }
        "/v1/embeddings" => return whole(&mut out, "200 OK", SERVED_EMBEDDING),
        "/v1/rerank" => return whole(&mut out, "200 OK", SERVED_RERANK),
        "/v1/audio/transcriptions" | "/v1/audio/translations" => {
            return whole(&mut out, "200 OK", SERVED_TRANSCRIPTION);
        }
        "/v1/audio/speech" => return bytes(&mut out, "audio/wav", &served_audio()),
        "/v1/images/generations" | "/v1/images/edits" if options.image_bytes => {
            return bytes(&mut out, "image/png", SERVED_PNG);
        }
        "/v1/images/generations" | "/v1/images/edits" => {
            return whole(&mut out, "200 OK", SERVED_IMAGES);
        }
        _ => {}
    }
    let streamed = String::from_utf8_lossy(body)
        .replace(' ', "")
        .contains(r#""stream":true"#);
    if !streamed {
        let answer = if options.no_usage {
            SERVED_WITHOUT_USAGE
        } else {
            SERVED_ANSWER
        };
        return whole(&mut out, "200 OK", answer);
    }
    // A stream states its usage only when the request asks for it, as a real engine does
    // (`stream_options.include_usage`): a client that forgets gets no count.
    let asks_usage = String::from_utf8_lossy(body)
        .replace(' ', "")
        .contains(r#""include_usage":true"#);
    // A stream: each event its own chunk, sent as it is made.
    if options.to_the_bound || options.ignore_bound {
        let bound = if options.ignore_bound {
            None
        } else {
            max_tokens(body)
        };
        return endless(out, options, bound, asks_usage);
    }
    write!(
        out,
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n{NOT_TO_BE_PASSED_ON}transfer-encoding: chunked\r\nconnection: close\r\n\r\n"
    )?;
    out.flush()?;
    let mut events: Vec<String> = TOKENS
        .iter()
        .map(|token| format!("data: {{\"token\":\"{token}\"}}\n\n"))
        .collect();
    if !options.no_usage && asks_usage {
        events.push(format!("data: {{\"usage\":{SERVED_USAGE}}}\n\n"));
    }
    events.push("data: [DONE]\n\n".to_owned());
    for (sent, event) in events.iter().enumerate() {
        if options.close_mid_stream && sent == 1 {
            // Closed in the middle: no last chunk, so the stream is known to be cut.
            return Ok(());
        }
        write!(out, "{:x}\r\n{event}\r\n", event.len())?;
        out.flush()?;
        std::thread::sleep(stream_gap(options, options.stream_gap_ms));
    }
    write!(out, "0\r\n\r\n")?;
    out.flush()
}

/// The gap between two events of a stream: `millis`, or `--stream-gap-percent` of it, at
/// least a microsecond when it is not nought.
fn stream_gap(options: &Options, millis: u64) -> Duration {
    match options.stream_gap_percent {
        None => Duration::from_millis(millis),
        Some(percent) => {
            let micros = millis.saturating_mul(1000).saturating_mul(percent) / 100;
            Duration::from_micros(if millis == 0 { 0 } else { micros.max(1) })
        }
    }
}

/// The `max_tokens` of a request's body, read the plain way this program reads a body: the
/// digits after the field's name. `None`: the request states none.
fn max_tokens(body: &[u8]) -> Option<u64> {
    let text = String::from_utf8_lossy(body).replace(' ', "");
    let after = text.split(r#""max_tokens":"#).nth(1)?;
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// A stream of one token after another until `bound` tokens are sent — for ever without one,
/// until the client goes or the program's life ends — then the usage and the end.
fn endless(
    mut out: &TcpStream,
    options: &Options,
    bound: Option<u64>,
    asks_usage: bool,
) -> std::io::Result<()> {
    write!(
        out,
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n{NOT_TO_BE_PASSED_ON}transfer-encoding: chunked\r\nconnection: close\r\n\r\n"
    )?;
    out.flush()?;
    // Tokens are made at a rate, one a gap, on a schedule kept from the first: the next is due
    // a gap after the last was due, not a gap after it went. A program kept waiting on a
    // crowded machine wakes late; sleeping a whole gap after every late token would add that
    // lateness to every token, until the gap — the speed this stream stands for — no longer
    // showed in it. On the schedule a late token is followed by the ones that are due at once,
    // and the stream takes its gaps' time, give or take one late wake.
    let gap = stream_gap(options, options.stream_gap_ms.max(1));
    let began = Instant::now();
    let mut sent: u32 = 0;
    while bound.is_none_or(|bound| u64::from(sent) < bound) {
        let event = "data: {\"token\":\"more\"}\n\n";
        write!(out, "{:x}\r\n{event}\r\n", event.len())?;
        out.flush()?;
        sent = sent.saturating_add(1);
        let due = began + gap.saturating_mul(sent);
        let wait = due.saturating_duration_since(Instant::now());
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }
    let usage =
        format!("data: {{\"usage\":{{\"prompt_tokens\":4,\"completion_tokens\":{sent}}}}}\n\n");
    let ends: &[&str] = if asks_usage && !options.no_usage {
        &[usage.as_str(), "data: [DONE]\n\n"]
    } else {
        &["data: [DONE]\n\n"]
    };
    for event in ends {
        write!(out, "{:x}\r\n{event}\r\n", event.len())?;
    }
    write!(out, "0\r\n\r\n")?;
    out.flush()
}

fn route(
    serving: &Serving<'_>,
    method: &str,
    path: &str,
    body: &str,
    authorised: bool,
) -> (&'static str, &'static str, String) {
    let ready = !serving.options.never_ready && Instant::now() >= serving.ready_at;
    if !authorised {
        return (
            "401 Unauthorized",
            JSON,
            r#"{"error":"no credential"}"#.into(),
        );
    }
    match (method, path) {
        ("GET", READY_ROUTE) if ready => ("200 OK", JSON, r#"{"ready":true}"#.into()),
        ("GET", READY_ROUTE) | ("POST", COMPLETE_ROUTE) if !ready => {
            ("503 Service Unavailable", JSON, r#"{"ready":false}"#.into())
        }
        ("POST", COMPLETE_ROUTE) if serving.options.fail_proof => (
            "500 Internal Server Error",
            JSON,
            r#"{"error":"told to fail its proof"}"#.into(),
        ),
        ("POST", COMPLETE_ROUTE) if body.replace(' ', "").contains(r#""stream":true"#) => {
            let mut events = String::new();
            for token in TOKENS {
                let _ = write!(events, "data: {{\"token\":\"{token}\"}}\n\n");
            }
            events.push_str("data: [DONE]\n\n");
            ("200 OK", "text/event-stream", events)
        }
        ("POST", COMPLETE_ROUTE) => {
            let tokens: Vec<String> = TOKENS.iter().map(|token| json_string(token)).collect();
            let text = format!(
                r#"{{"tokens":[{}],"text":{}}}"#,
                tokens.join(","),
                json_string(&TOKENS.join(" "))
            );
            ("200 OK", JSON, text)
        }
        ("GET", STARTED_ROUTE) => ("200 OK", JSON, started(serving)),
        ("POST", CRASH_ROUTE) => std::process::exit(i32::from(EXIT_CRASHED)),
        _ => ("404 Not Found", JSON, r#"{"error":"no such route"}"#.into()),
    }
}

/// What it was started with, as JSON. A value it was not given is `null`, never nought.
fn started(serving: &Serving<'_>) -> String {
    let optional = |value: Option<u64>| value.map_or_else(|| "null".to_owned(), |n| n.to_string());
    let arguments: Vec<String> = serving.arguments.iter().map(|a| json_string(a)).collect();
    format!(
        r#"{{"port":{},"sequences":{},"context":{},"model":{},"arguments":[{}]}}"#,
        serving.port,
        optional(serving.options.sequences),
        optional(serving.options.context),
        serving
            .options
            .model
            .as_deref()
            .map_or_else(|| "null".to_owned(), json_string),
        arguments.join(",")
    )
}

fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            control if u32::from(control) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(control));
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

// ── the report: what the program was really given ────────────────────────────

/// What a stand-in engine was started with, as it wrote it to the file [`REPORT_ENV`] names.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    /// Every argument after the program's own name, in order.
    pub arguments: Vec<String>,
    /// Every variable of its environment.
    pub environment: BTreeMap<String, String>,
    /// Its working folder. `None`: the system did not say.
    pub working_folder: Option<String>,
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn unhex(text: &str) -> Option<String> {
    let bytes: Option<Vec<u8>> = (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

/// Writes the report in a form no argument can break: one line per value, each value in
/// hexadecimal. The file appears whole or not at all.
fn write_report(path: &Path, arguments: &[String]) -> std::io::Result<()> {
    let text = report_text(arguments);
    let mut partial = path.as_os_str().to_owned();
    partial.push(".part");
    std::fs::write(&partial, text)?;
    std::fs::rename(&partial, path)
}

/// The report's lines: every argument, every variable and the working folder, in hex.
fn report_text(arguments: &[String]) -> String {
    let mut text = String::new();
    for argument in arguments {
        let _ = writeln!(text, "arg {}", hex(argument.as_bytes()));
    }
    for (name, value) in std::env::vars_os() {
        let _ = writeln!(
            text,
            "env {} {}",
            hex(name.to_string_lossy().as_bytes()),
            hex(value.to_string_lossy().as_bytes())
        );
    }
    if let Ok(folder) = std::env::current_dir() {
        let _ = writeln!(text, "cwd {}", hex(folder.to_string_lossy().as_bytes()));
    }
    text
}

/// Reads a report back. `None`: the file is not there yet, or is not a report.
pub fn read_report(path: &Path) -> Option<Report> {
    parse_report(&std::fs::read_to_string(path).ok()?)
}

/// Reads a report back from what the program wrote on its output, when [`REPORT_ENV`] was
/// [`REPORT_TO_OUTPUT`]: every line that begins with [`REPORT_LINE`], whatever else is between
/// them. `None`: there is no report in it, or it is not whole.
pub fn report_in_output(output: &str) -> Option<Report> {
    let lines: Vec<&str> = output
        .lines()
        .filter_map(|line| line.strip_prefix(REPORT_LINE))
        .collect();
    if lines.is_empty() {
        return None;
    }
    parse_report(&lines.join("\n"))
}

fn parse_report(text: &str) -> Option<Report> {
    let mut report = Report::default();
    for line in text.lines() {
        let mut parts = line.splitn(3, ' ');
        match (parts.next()?, parts.next(), parts.next()) {
            ("arg", Some(value), None) => report.arguments.push(unhex(value)?),
            ("cwd", Some(value), None) => report.working_folder = Some(unhex(value)?),
            ("env", Some(name), Some(value)) => {
                report.environment.insert(unhex(name)?, unhex(value)?);
            }
            _ => return None,
        }
    }
    Some(report)
}

// ── where the program is, for the tests of other crates ──────────────────────

/// The stand-in engine's program, built now if it is not built yet.
///
/// For tests only. A test of another crate cannot be handed the path of this crate's program
/// by the build, so this asks the build tool for it: a build that has nothing to do answers
/// in a fraction of a second. The program is built once per test process.
///
/// # Panics
///
/// When the build tool cannot be run or does not build the program.
pub fn binary() -> PathBuf {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(build).clone()
}

fn build() -> PathBuf {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let tool = std::env::var_os("CARGO").unwrap_or_else(|| env!("CARGO").into());
    let output = Command::new(tool)
        .args(["build", "--quiet", "--message-format", "json"])
        .args(["--package", env!("CARGO_PKG_NAME")])
        .args(["--bin", env!("CARGO_PKG_NAME")])
        .current_dir(&workspace)
        .stdin(Stdio::null())
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => {
            panic!("the build tool could not be run to build the stand-in engine: {error}")
        }
    };
    let messages = String::from_utf8_lossy(&output.stdout);
    match executable_of(&messages) {
        Some(program) if output.status.success() && program.is_file() => program,
        _ => panic!(
            "the stand-in engine was not built ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ),
    }
}

/// A stand-in engine a test started, listening on a port it bound itself. Ended, and waited
/// for, when it is dropped.
///
/// For tests only. A test that chose a free port and handed it to the program had to give the
/// port up first, and between the two another program could take it — another test's
/// stand-in engine among them, which then answered both tests. Here the program binds a port
/// the system chooses and keeps it, and the test is told which.
pub struct Listening {
    child: Child,
    port: u16,
}

impl Listening {
    /// Starts `command` — the stand-in engine's program with the test's own arguments and
    /// environment, and no `--port` — listening on a port the system chooses, and returns
    /// once the program has said which. Its output is read on a thread of its own, to the
    /// end, so that a program that writes a lot is never held up by a full pipe.
    ///
    /// # Panics
    ///
    /// When the program cannot be started, ends before it listens, or does not say it
    /// listens within [`LISTEN_WITHIN`].
    pub fn start(mut command: Command) -> Self {
        command
            .args([PORT, "0"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => panic!("the stand-in engine could not be started: {error}"),
        };
        let Some(output) = child.stdout.take() else {
            panic!("the stand-in engine's output was not handed to the test")
        };
        let (said, heard) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut said = Some(said);
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                if let Some(port) = line.strip_prefix(LISTENING).and_then(|p| p.parse().ok())
                    && let Some(said) = said.take()
                {
                    let _ = said.send(port);
                }
            }
        });
        match heard.recv_timeout(LISTEN_WITHIN) {
            Ok(port) => Self { child, port },
            Err(why) => {
                let _ = child.kill();
                let ended = child.wait();
                panic!("the stand-in engine did not say it listens ({why:?}; {ended:?})")
            }
        }
    }

    /// The port it listens on.
    pub const fn port(&self) -> u16 {
        self.port
    }

    /// The process, for a test that ends it itself or waits for it to end.
    pub fn child(&mut self) -> &mut Child {
        &mut self.child
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The program's path in the build tool's messages.
fn executable_of(messages: &str) -> Option<PathBuf> {
    const FIELD: &str = "\"executable\":\"";
    let line = messages.lines().rev().find(|line| line.contains(FIELD))?;
    let mut rest = line[line.find(FIELD)? + FIELD.len()..].chars();
    let mut path = String::new();
    loop {
        match rest.next()? {
            '"' => return Some(PathBuf::from(path)),
            '\\' => path.push(rest.next()?),
            other => path.push(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_tag_replaces_only_the_prefix_of_the_requested_output() {
        assert_eq!(job_output(4, b""), [0, 1, 2, 3]);
        assert_eq!(job_output(4, b"j2"), [b'j', b'2', 2, 3]);
        assert_eq!(job_output(1, b"j2"), b"j");
        assert_eq!(job_output(0, b"j2"), b"");
        assert_eq!(&job_output(253, b"j2")[250..], [250, 0, 1]);
    }

    #[test]
    fn a_report_survives_any_value() {
        for value in ["", "two words", "quote\"d", "%VAR%", "a&b^c", "ünï ✓"] {
            assert_eq!(unhex(&hex(value.as_bytes())).as_deref(), Some(value));
        }
    }

    #[test]
    fn the_programs_path_is_read_out_of_a_build_message() {
        let message =
            r#"{"reason":"compiler-artifact","executable":"C:\\a b\\standin.exe","fresh":true}"#;
        assert_eq!(
            executable_of(message),
            Some(PathBuf::from(r"C:\a b\standin.exe"))
        );
    }

    #[test]
    fn an_unknown_argument_is_ignored_and_a_known_one_is_read() {
        let arguments: Vec<String> = ["--what", "--port", "81", "x", "--sequences", "1"]
            .iter()
            .map(|a| (*a).to_owned())
            .collect();
        let options = Options::parse(&arguments);
        assert_eq!(options.port, Some(81));
        assert_eq!(options.sequences, Some(1));
        assert_eq!(
            options.context, None,
            "what was not given is absent, not nought"
        );
    }

    #[test]
    fn one_configuration_of_several_is_held() {
        let parsed = |given: &str| {
            let arguments: Vec<String> = ["--never-ready-when", given, "1", "--port", "81"]
                .iter()
                .map(|a| (*a).to_owned())
                .collect();
            Options::parse(&arguments)
        };
        assert!(parsed("1").never_ready);
        assert!(!parsed("8").never_ready);
        // What follows is read as ever.
        assert_eq!(parsed("8").port, Some(81));
    }
}
