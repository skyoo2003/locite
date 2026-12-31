// SPDX-License-Identifier: GPL-3.0-or-later
//! PDFium, the image decoders, and OCR run in helper processes, so a crash, a runaway
//! allocation, or a hang in them fails one file instead of the app (ADR-084).
//!
//! A helper is the app's own binary started with [`HELPER_ARG`]. The parent opens each file
//! through `ScopedPath` and sends its bytes; the helper is given no path, opens no file and no
//! DB, holds no key, and has no network: a sandbox profile on macOS, a seccomp filter on
//! Linux. A watchdog in the parent kills a helper that outgrows `Limits::memory_bytes` or
//! overruns its request's deadline, and the largest ones when all together outgrow
//! `Limits::total_bytes`.

pub mod sys;
pub mod wire;

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, Once, Weak};
use std::time::{Duration, Instant};

use super::error::ParseError;
use super::image::ImageParser;
use super::ocr::{OcrEngine, OcrLang};
use super::parser::{read_capped, Locator, PageOcr, ParsedDocument, Parser};
use super::pdf::PdfParser;
use crate::security::paths::ScopedPath;
pub use wire::{Kind, Request, Response};

/// The argument that makes the app binary a parse helper. The PDFium library path follows it.
pub const HELPER_ARG: &str = "--parse-helper";
/// The helper's first bytes. The parent skips anything before them, such as a test harness's
/// banner when a test binary stands in for the app.
const MAGIC: &[u8; 8] = b"LCTPARSE";
const FIRST_BACKOFF: Duration = Duration::from_millis(100);
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// How to start a helper.
#[derive(Clone)]
pub struct HelperCommand {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// The helper starts with an empty environment plus these.
    pub envs: Vec<(OsString, OsString)>,
}

impl HelperCommand {
    /// The running app's binary with `--parse-helper <pdfium>`.
    pub fn app(pdfium: &Path) -> Self {
        Self {
            // A missing exe makes every isolated parse fail as retryable `HelperUnavailable`.
            program: std::env::current_exe().unwrap_or_default(),
            args: vec![HELPER_ARG.into(), pdfium.into()],
            envs: Vec::new(),
        }
    }

    fn spawn(&self) -> io::Result<Child> {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args)
            .env_clear()
            .envs(self.envs.iter().map(|(k, v)| (k, v)))
            .env(sys::PARENT_ENV, std::process::id().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // A parser's own messages could quote the document (rule 5).
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
            cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        }
        cmd.spawn()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Longest a parse may take. Parsing never runs OCR.
    pub parse: Duration,
    /// Longest one page's OCR may take.
    pub ocr: Duration,
    /// A helper that uses more memory than this is killed.
    pub memory_bytes: u64,
    /// When all helpers together use more than this, the largest are killed.
    pub total_bytes: u64,
    /// How often the watchdog looks.
    pub tick: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        const MIN_MEMORY: u64 = 2 << 30;
        let memory_bytes = sys::physical_memory().map_or(MIN_MEMORY, |m| (m / 4).max(MIN_MEMORY));
        Self {
            parse: Duration::from_secs(2 * 60),
            ocr: Duration::from_secs(15 * 60),
            memory_bytes,
            total_bytes: memory_bytes * 2,
            tick: Duration::from_secs(1),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kill {
    TimedOut,
    OutOfMemory,
}

/// What the watchdog shares with the thread using a helper.
struct Watch {
    child: Child,
    deadline: Option<Instant>,
    killed: Option<Kill>,
}

impl Watch {
    fn kill(&mut self, why: Kill) {
        // The pid is still this helper's: only the thread holding it reaps it.
        let _ = self.child.kill();
        self.killed = Some(why);
    }
}

struct Watched {
    pid: u32,
    watch: Mutex<Watch>,
}

impl Watched {
    /// Sets the deadline and takes the reason the watchdog killed the helper, if it did.
    fn arm(&self, deadline: Option<Instant>) -> Option<Kill> {
        let mut w = lock(&self.watch);
        w.deadline = deadline;
        w.killed.take()
    }

    fn usable(&self) -> bool {
        let mut w = lock(&self.watch);
        w.killed.is_none() && matches!(w.child.try_wait(), Ok(None))
    }
}

struct Helper {
    watched: Arc<Watched>,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    ready: bool,
}

impl Helper {
    fn exchange(&mut self, req: &Request) -> Result<Response, wire::WireError> {
        if !self.ready {
            skip_to_magic(&mut self.stdout)?;
            self.ready = true;
        }
        wire::write_request(&mut self.stdin, req)?;
        wire::read_response(&mut self.stdout)
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let mut w = lock(&self.watched.watch);
        let _ = w.child.kill();
        let _ = w.child.wait();
    }
}

fn skip_to_magic(r: &mut impl BufRead) -> io::Result<()> {
    let mut seen = Vec::with_capacity(MAGIC.len());
    for byte in Read::bytes(r).take(64 * 1024) {
        seen.push(byte?);
        if seen.ends_with(MAGIC) {
            return Ok(());
        }
        if seen.len() > 4 * 1024 {
            seen.drain(..seen.len() - MAGIC.len());
        }
    }
    Err(io::ErrorKind::UnexpectedEof.into())
}

/// Helpers kept warm between files. A parse worker takes one for each call, so the pool holds
/// at most as many as there are parse workers.
pub struct HelperPool {
    cmd: HelperCommand,
    limits: Limits,
    idle: Mutex<Vec<Helper>>,
    live: Mutex<Vec<Weak<Watched>>>,
    /// Helper deaths since the last good answer; each one doubles the wait before a restart.
    deaths: Mutex<u32>,
    watchdog: Once,
}

impl HelperPool {
    pub fn new(cmd: HelperCommand, limits: Limits) -> Arc<Self> {
        Arc::new(Self {
            cmd,
            limits,
            idle: Mutex::new(Vec::new()),
            live: Mutex::new(Vec::new()),
            deaths: Mutex::new(0),
            watchdog: Once::new(),
        })
    }

    /// Sends one request to a helper. A helper that dies or is killed before it answers makes
    /// this `Crashed` or `TimedOut`; the next call starts a new one. A page whose OCR fails is
    /// tried once more in a new helper.
    pub fn call(self: &Arc<Self>, req: &Request) -> Result<Response, ParseError> {
        let helper = match self.take_idle() {
            Some(h) => h,
            None => self.spawn()?,
        };
        let resp = self.run(helper, req)?;
        if ocr_failed(&resp) {
            return self.run(self.spawn()?, req);
        }
        Ok(resp)
    }

    /// Sends one request to `helper` and keeps it warm if it can take another.
    fn run(&self, mut helper: Helper, req: &Request) -> Result<Response, ParseError> {
        let limit = match req {
            Request::Parse { .. } | Request::RenderPage { .. } => self.limits.parse,
            Request::OcrPage { .. } => self.limits.ocr,
        };
        helper.watched.arm(Some(Instant::now() + limit));
        let result = helper.exchange(req);
        let killed = helper.watched.arm(None);
        match result {
            Ok(resp) => {
                *lock(&self.deaths) = 0;
                // Core ML's cache can be emptied while Vision has the model open. Vision then
                // fails every page until its process ends (ADR-106).
                if killed.is_none() && !ocr_failed(&resp) {
                    lock(&self.idle).push(helper);
                }
                Ok(resp)
            }
            Err(_) => {
                drop(helper);
                *lock(&self.deaths) += 1;
                Err(match killed {
                    Some(Kill::TimedOut) => ParseError::TimedOut,
                    Some(Kill::OutOfMemory) | None => ParseError::Crashed,
                })
            }
        }
    }

    /// An idle helper that is still alive; dead ones are dropped, so a helper that died between
    /// files never fails the next file.
    fn take_idle(&self) -> Option<Helper> {
        let mut idle = lock(&self.idle);
        while let Some(h) = idle.pop() {
            if h.watched.usable() {
                return Some(h);
            }
        }
        None
    }

    fn spawn(self: &Arc<Self>) -> Result<Helper, ParseError> {
        let deaths = *lock(&self.deaths);
        if deaths > 0 {
            std::thread::sleep((FIRST_BACKOFF * 2u32.pow(deaths.min(10) - 1)).min(MAX_BACKOFF));
        }
        self.watchdog.call_once(|| {
            let pool = Arc::downgrade(self);
            let tick = self.limits.tick;
            let _ = std::thread::Builder::new()
                .name("parse-watchdog".into())
                .spawn(move || watchdog(pool, tick));
        });
        let mut child = self.cmd.spawn().map_err(ParseError::HelperUnavailable)?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ParseError::HelperUnavailable(
                io::ErrorKind::BrokenPipe.into(),
            ));
        };
        let watched = Arc::new(Watched {
            pid: child.id(),
            watch: Mutex::new(Watch {
                child,
                deadline: None,
                killed: None,
            }),
        });
        lock(&self.live).push(Arc::downgrade(&watched));
        Ok(Helper {
            watched,
            stdin,
            stdout: BufReader::new(stdout),
            ready: false,
        })
    }

    fn enforce(&self) {
        let now = Instant::now();
        let mut sizes = Vec::new();
        lock(&self.live).retain(|w| {
            let Some(h) = w.upgrade() else {
                return false;
            };
            let mut watch = lock(&h.watch);
            if watch.killed.is_some() {
                return true;
            }
            let size = sys::memory(h.pid).unwrap_or(0);
            if watch.deadline.is_some_and(|d| now >= d) {
                watch.kill(Kill::TimedOut);
            } else if size > self.limits.memory_bytes {
                watch.kill(Kill::OutOfMemory);
            } else {
                drop(watch);
                sizes.push((size, h));
            }
            true
        });
        sizes.sort_unstable_by_key(|(size, _)| std::cmp::Reverse(*size));
        let mut total: u64 = sizes.iter().map(|(size, _)| size).sum();
        for (size, h) in sizes {
            if total <= self.limits.total_bytes {
                break;
            }
            lock(&h.watch).kill(Kill::OutOfMemory);
            total -= size;
        }
    }
}

fn ocr_failed(resp: &Response) -> bool {
    matches!(resp, Response::Failed(ParseError::Ocr(_)))
}

fn watchdog(pool: Weak<HelperPool>, tick: Duration) {
    loop {
        std::thread::sleep(tick);
        match pool.upgrade() {
            Some(p) => p.enforce(),
            None => return,
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The registry's parser for one kind that runs in a helper.
pub struct IsolatedParser {
    kind: Kind,
    pool: Arc<HelperPool>,
    /// Reads pages in this process from bitmaps the helper draws. A vision model sits here:
    /// one copy for the app, where a helper's memory limit would kill it (ADR-084).
    reader: Option<Arc<dyn OcrEngine>>,
}

impl IsolatedParser {
    pub fn new(kind: Kind, pool: Arc<HelperPool>, reader: Option<Arc<dyn OcrEngine>>) -> Self {
        Self { kind, pool, reader }
    }
}

impl Parser for IsolatedParser {
    fn supports(&self, ext: &str) -> bool {
        self.kind.supports(ext)
    }

    fn parse(&self, path: &ScopedPath) -> Result<ParsedDocument, ParseError> {
        let (bytes, meta) = read_capped(path)?;
        let req = Request::Parse {
            kind: self.kind,
            bytes,
        };
        match self.pool.call(&req)? {
            Response::Parsed(mut doc) => {
                // The helper never sees the file, so its dates come from here.
                doc.meta.created = meta.created;
                doc.meta.modified = meta.modified;
                Ok(doc)
            }
            Response::Failed(e) => Err(e),
            Response::Page(_) | Response::Image(_) => Err(ParseError::Crashed),
        }
    }

    fn ocr_page(&self, path: &ScopedPath, page: u32) -> Result<PageOcr, ParseError> {
        let (bytes, _) = read_capped(path)?;
        let Some(reader) = &self.reader else {
            let req = Request::OcrPage {
                kind: self.kind,
                page,
                bytes,
            };
            return match self.pool.call(&req)? {
                Response::Page(p) => Ok(p),
                Response::Failed(e) => Err(e),
                Response::Parsed(_) | Response::Image(_) => Err(ParseError::Crashed),
            };
        };
        let req = Request::RenderPage {
            kind: self.kind,
            page,
            bytes,
        };
        let drawn = match self.pool.call(&req)? {
            Response::Image(p) => p,
            Response::Failed(e) => return Err(e),
            Response::Parsed(_) | Response::Page(_) => return Err(ParseError::Crashed),
        };
        let locator = match self.kind {
            Kind::Pdf => Locator::Page(page),
            Kind::Png | Kind::Jpeg => Locator::Image,
        };
        drawn.read(&**reader, &[OcrLang::KoKr, OcrLang::EnUs], locator)
    }
}

/// The parsers a helper runs.
pub struct Parsers {
    pdf: Result<PdfParser, ParseError>,
    png: ImageParser,
    jpeg: ImageParser,
}

impl Parsers {
    /// Binds PDFium from `pdfium`. Without it, every PDF fails as `PdfiumUnavailable`.
    pub fn load(pdfium: &Path) -> Self {
        let ocr: Arc<dyn super::ocr::OcrEngine> = Arc::from(super::ocr::default_engine());
        Self {
            pdf: PdfParser::new(pdfium, ocr.clone()),
            png: ImageParser::png(ocr.clone()),
            jpeg: ImageParser::jpeg(ocr),
        }
    }

    pub fn handle(&self, req: Request) -> Response {
        let result = match req {
            Request::Parse { kind, bytes } => match kind {
                Kind::Pdf => self.pdf().and_then(|p| p.parse_bytes(bytes)),
                Kind::Png => self.png.parse_bytes(bytes),
                Kind::Jpeg => self.jpeg.parse_bytes(bytes),
            }
            .map(Response::Parsed),
            Request::OcrPage { kind, page, bytes } => match kind {
                Kind::Pdf => self.pdf().and_then(|p| p.ocr_bytes(bytes, page)),
                Kind::Png => self.png.ocr_bytes(bytes),
                Kind::Jpeg => self.jpeg.ocr_bytes(bytes),
            }
            .map(Response::Page),
            Request::RenderPage { kind, page, bytes } => match kind {
                Kind::Pdf => self.pdf().and_then(|p| p.render_bytes(bytes, page)),
                Kind::Png => self.png.render_bytes(bytes),
                Kind::Jpeg => self.jpeg.render_bytes(bytes),
            }
            .map(Response::Image),
        };
        result.unwrap_or_else(Response::Failed)
    }

    fn pdf(&self) -> Result<&PdfParser, ParseError> {
        self.pdf.as_ref().map_err(|_| ParseError::PdfiumUnavailable)
    }
}

/// The app's helper: its binary run with `--parse-helper <pdfium>`.
pub fn serve_parsers(pdfium: &Path) -> ! {
    let parsers = Parsers::load(pdfium);
    serve(move |req| parsers.handle(req))
}

/// Answers requests on stdin until EOF or the parent's death. Call it after loading every
/// library the handler needs: from here on the helper has no network.
pub fn serve(handle: impl Fn(Request) -> Response) -> ! {
    sys::die_with_parent();
    sys::lower_priority();
    // Fail closed: a helper that could reach the network or leave a dump never answers.
    if !sys::deny_core_dump() || !sys::deny_network() {
        std::process::exit(2);
    }
    let mut input = io::stdin().lock();
    let mut out = io::BufWriter::new(io::stdout().lock());
    if out.write_all(MAGIC).and_then(|()| out.flush()).is_err() {
        std::process::exit(0);
    }
    loop {
        let Ok(Some(req)) = wire::read_request(&mut input) else {
            std::process::exit(0);
        };
        if wire::write_response(&mut out, &handle(req)).is_err() {
            std::process::exit(0);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use crate::ingest::error::OcrError;
    use crate::ingest::parser::{DocKind, DocMeta, Locator, PageInfo, TextUnit};

    pub const CRASH: &[u8] = b"LOCITE-TEST-CRASH";
    const GROW: &[u8] = b"LOCITE-TEST-GROW";
    /// Holds 300 MB, under a helper's own limit, and never answers.
    const HOLD: &[u8] = b"LOCITE-TEST-HOLD";
    /// Maps the file whose path follows it and reads every page of it.
    #[cfg(target_os = "macos")]
    const MAP: &[u8] = b"LOCITE-TEST-MAP";
    const SLEEP: &[u8] = b"LOCITE-TEST-SLEEP";
    const PROBE: &[u8] = b"LOCITE-TEST-PROBE";
    /// Makes the folder whose path follows it.
    const MKDIR: &[u8] = b"LOCITE-TEST-MKDIR";
    const LOSE_MODEL: &[u8] = b"LOCITE-TEST-LOSE-MODEL";
    const NO_OCR: &[u8] = b"LOCITE-TEST-NO-OCR";
    const ENTRY: &str = "ingest::isolate::tests::test_helper_entry";
    const MODE_ENV: &str = "LOCITE_TEST_HELPER";

    fn has(bytes: &[u8], marker: &[u8]) -> bool {
        bytes.windows(marker.len()).any(|w| w == marker)
    }

    /// Holds a whole file in resident memory for longer than a few watchdog ticks.
    #[cfg(target_os = "macos")]
    fn map_and_wait(path: &str) {
        use std::os::fd::AsRawFd;
        let file = std::fs::File::open(path).unwrap();
        let len = file.metadata().unwrap().len() as usize;
        // SAFETY: a new read-only mapping of an open file, read only within its length.
        unsafe {
            let map = libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            );
            assert_ne!(map, libc::MAP_FAILED);
            for at in (0..len).step_by(4096) {
                std::ptr::read_volatile(map.cast::<u8>().add(at));
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }

    /// The test helper: crashes, grows, sleeps, or loses its OCR for good on a marker; otherwise
    /// returns the bytes as one page of text.
    fn test_handle(req: Request, probe: impl Fn() -> String) -> Response {
        let bytes = req.bytes();
        if has(bytes, CRASH) {
            std::process::abort();
        }
        if has(bytes, GROW) {
            let mut hoard: Vec<Vec<u8>> = Vec::new();
            loop {
                hoard.push(vec![1u8; 16 << 20]);
            }
        }
        if has(bytes, HOLD) {
            let held = std::hint::black_box(vec![1u8; 300 << 20]);
            std::thread::sleep(Duration::from_secs(3600));
            drop(held);
        }
        #[cfg(target_os = "macos")]
        if let Some(path) = bytes.strip_prefix(MAP) {
            map_and_wait(std::str::from_utf8(path).unwrap());
        }
        if has(bytes, SLEEP) {
            std::thread::sleep(Duration::from_secs(3600));
        }
        static MODEL_LOST: AtomicBool = AtomicBool::new(false);
        if has(bytes, LOSE_MODEL) {
            MODEL_LOST.store(true, Ordering::SeqCst);
        }
        if matches!(req, Request::OcrPage { .. })
            && (has(bytes, NO_OCR) || MODEL_LOST.load(Ordering::SeqCst))
        {
            return Response::Failed(OcrError::Engine("test").into());
        }
        let text = if has(bytes, PROBE) {
            probe()
        } else if let Some(dir) = bytes.strip_prefix(MKDIR) {
            let made = std::fs::create_dir(std::str::from_utf8(dir).unwrap());
            if made.is_ok() { "made" } else { "denied" }.to_owned()
        } else {
            String::from_utf8_lossy(bytes).into_owned()
        };
        let unit = TextUnit {
            locator: Locator::Page(1),
            text,
            spans: Vec::new(),
        };
        match req {
            Request::Parse { .. } => Response::Parsed(ParsedDocument {
                kind: DocKind::Pdf,
                units: vec![unit],
                meta: DocMeta {
                    title: None,
                    created: None,
                    modified: None,
                },
                pages: vec![PageInfo {
                    number: 1,
                    needs_ocr: false,
                    has_tables: false,
                }],
            }),
            Request::OcrPage { .. } => Response::Page(PageOcr {
                unit: Some(unit),
                has_tables: false,
            }),
            // The "text layer" is the file's bytes.
            Request::RenderPage { .. } => Response::Image(super::super::parser::PageImage {
                image: image::RgbaImage::new(1, 1),
                layer_chars: super::super::parser::non_ws(&unit.text) as u32,
                grid: false,
            }),
        }
    }

    /// What the helper may do: connect to a closed local port, and write a temp file.
    fn probe_sandbox() -> String {
        // SAFETY: a plain socket and sockaddr_in built here; both outlive the calls.
        let connect = unsafe {
            let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
            // macOS denies the connect, Linux the socket itself.
            let socket_denied =
                fd < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
            let mut addr: libc::sockaddr_in = std::mem::zeroed();
            addr.sin_family = libc::AF_INET as libc::sa_family_t;
            addr.sin_port = 1u16.to_be();
            addr.sin_addr.s_addr = u32::from_be_bytes([127, 0, 0, 1]).to_be();
            let r = libc::connect(
                fd,
                (&addr as *const libc::sockaddr_in).cast(),
                std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
            );
            let e = std::io::Error::last_os_error().raw_os_error();
            libc::close(fd);
            if r == 0 {
                "connected".to_owned()
            } else if socket_denied || e == Some(libc::EPERM) {
                "denied".to_owned()
            } else {
                "refused".to_owned()
            }
        };
        #[cfg(target_os = "linux")]
        if !other_sockets_denied() {
            return "other sockets open".to_owned();
        }
        let path = std::env::temp_dir().join(format!("parse-probe-{}", std::process::id()));
        let write = match std::fs::write(&path, b"x") {
            Ok(()) => {
                let _ = std::fs::remove_file(&path);
                "written"
            }
            Err(_) => "denied",
        };
        format!("{connect} {write}")
    }

    /// Runs only as a helper started by `test_command`: this test binary stands in for the app.
    #[test]
    fn test_helper_entry() {
        let mode = std::env::var_os(MODE_ENV);
        if let Some(pdfium) = mode.as_ref().filter(|m| *m != "1") {
            serve_parsers(Path::new(pdfium));
        }
        if mode.is_some() {
            // Started before the sandbox, as a library's own thread would be.
            let (ask, asked) = std::sync::mpsc::channel::<()>();
            let (tell, told) = std::sync::mpsc::channel();
            std::thread::spawn(move || asked.iter().try_for_each(|()| tell.send(probe_sandbox())));
            serve(move |req| {
                test_handle(req, || {
                    ask.send(()).unwrap();
                    format!("{}, {}", probe_sandbox(), told.recv().unwrap())
                })
            });
        }
    }

    pub fn test_command() -> HelperCommand {
        HelperCommand {
            program: std::env::current_exe().unwrap(),
            args: [ENTRY, "--exact", "--nocapture", "--test-threads=1"]
                .map(OsString::from)
                .to_vec(),
            envs: vec![(MODE_ENV.into(), "1".into())],
        }
    }

    pub fn fast_limits() -> Limits {
        Limits {
            parse: Duration::from_secs(2),
            ocr: Duration::from_secs(2),
            memory_bytes: 512 << 20,
            total_bytes: 1 << 30,
            tick: Duration::from_millis(50),
        }
    }

    fn parse(pool: &Arc<HelperPool>, bytes: &[u8]) -> Result<String, ParseError> {
        let req = Request::Parse {
            kind: Kind::Pdf,
            bytes: bytes.to_vec(),
        };
        match pool.call(&req)? {
            Response::Parsed(d) => Ok(d.units[0].text.clone()),
            _ => panic!("not a document"),
        }
    }

    #[test]
    fn a_crash_fails_that_file_only_and_the_next_file_gets_a_new_helper() {
        let pool = HelperPool::new(test_command(), fast_limits());
        assert_eq!(parse(&pool, b"one").unwrap(), "one");
        let first = lock(&pool.idle)[0].watched.pid;
        assert!(matches!(parse(&pool, CRASH), Err(ParseError::Crashed)));
        assert_eq!(parse(&pool, b"two").unwrap(), "two");
        assert_ne!(lock(&pool.idle)[0].watched.pid, first);
    }

    #[test]
    fn a_helper_over_its_memory_limit_is_killed_as_crashed() {
        let pool = HelperPool::new(test_command(), fast_limits());
        let t = Instant::now();
        assert!(matches!(parse(&pool, GROW), Err(ParseError::Crashed)));
        assert!(t.elapsed() < Duration::from_secs(30));
        assert_eq!(parse(&pool, b"after").unwrap(), "after");
    }

    #[test]
    fn helpers_over_their_shared_memory_limit_lose_the_largest_only() {
        let limits = Limits {
            total_bytes: 200 << 20,
            ..fast_limits()
        };
        let pool = HelperPool::new(test_command(), limits);
        let small = pool.spawn().unwrap();
        assert!(matches!(parse(&pool, HOLD), Err(ParseError::Crashed)));
        assert!(small.watched.usable());
    }

    /// PDFium bounds how deep forms nest, not how many it reads: 40 forms that each draw the
    /// next one twice are 2^40 forms (ADR-144).
    #[cfg(target_os = "macos")]
    #[test]
    fn a_pdf_whose_forms_multiply_fails_alone() {
        use crate::ingest::pdf::tests::{build, text, DYLIB};
        let mut pdf = b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
            2 0 obj\n<< /Type /Pages /Count 1 /Kids [3 0 R] >>\nendobj\n\
            3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R \
            /Resources << /XObject << /N 5 0 R >> >> >>\nendobj\n\
            4 0 obj\n<< /Length 5 >>\nstream\n/N Do\nendstream\nendobj\n"
            .to_vec();
        for n in 5..45 {
            pdf.extend(
                format!(
                    "{n} 0 obj\n<< /Type /XObject /Subtype /Form /BBox [0 0 595 842] /Length 11 \
                     /Resources << /XObject << /N {} 0 R >> >> >>\nstream\n/N Do /N Do\n\
                     endstream\nendobj\n",
                    n + 1
                )
                .as_bytes(),
            );
        }
        // PDFium rebuilds the missing cross-reference table.
        pdf.extend(b"trailer\n<< /Root 1 0 R >>\n%%EOF\n");

        let mut cmd = test_command();
        cmd.envs = vec![(MODE_ENV.into(), DYLIB.into())];
        let limits = Limits {
            parse: Duration::from_secs(60),
            ..fast_limits()
        };
        let pool = HelperPool::new(cmd, limits);
        assert!(matches!(parse(&pool, &pdf), Err(ParseError::Crashed)));
        let good = build(&[&|d, p| text(d, p, 72.0, 760.0, "A page after it", 12.0)]);
        assert!(parse(&pool, &good).unwrap().contains("A page after it"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_helper_is_not_killed_for_resident_memory_it_only_shares() {
        let file = tempfile::NamedTempFile::new().unwrap();
        file.as_file().set_len(1 << 30).unwrap();
        let limits = Limits {
            parse: Duration::from_secs(60),
            ..fast_limits()
        };
        let pool = HelperPool::new(test_command(), limits);
        let bytes = [MAP, file.path().to_str().unwrap().as_bytes()].concat();
        assert!(parse(&pool, &bytes).is_ok());
    }

    #[test]
    fn a_hang_times_out_at_the_deadline_for_its_request() {
        let pool = HelperPool::new(test_command(), fast_limits());
        let t = Instant::now();
        assert!(matches!(parse(&pool, SLEEP), Err(ParseError::TimedOut)));
        assert!(t.elapsed() >= Duration::from_secs(2));
        assert_eq!(parse(&pool, b"after").unwrap(), "after");
        let ocr = Request::OcrPage {
            kind: Kind::Png,
            page: 1,
            bytes: b"page".to_vec(),
        };
        assert!(matches!(pool.call(&ocr), Ok(Response::Page(p)) if p.unit.is_some()));
    }

    fn ocr(pool: &Arc<HelperPool>, bytes: &[u8]) -> Result<Response, ParseError> {
        pool.call(&Request::OcrPage {
            kind: Kind::Pdf,
            page: 1,
            bytes: bytes.to_vec(),
        })
    }

    #[test]
    fn a_page_is_read_by_a_new_helper_when_the_warm_one_lost_its_ocr_model() {
        let pool = HelperPool::new(test_command(), fast_limits());
        parse(&pool, LOSE_MODEL).unwrap();
        for _ in 0..2 {
            assert!(matches!(ocr(&pool, b"scan"), Ok(Response::Page(p)) if p.unit.is_some()));
        }
    }

    #[test]
    fn a_page_no_helper_can_read_fails_and_the_next_page_is_read() {
        let pool = HelperPool::new(test_command(), fast_limits());
        assert!(matches!(
            ocr(&pool, NO_OCR),
            Ok(Response::Failed(ParseError::Ocr(_)))
        ));
        assert!(matches!(ocr(&pool, b"scan"), Ok(Response::Page(_))));
    }

    #[test]
    fn a_reader_in_the_app_reads_the_page_the_helper_draws() {
        struct Fixed;
        impl OcrEngine for Fixed {
            fn recognize(
                &self,
                _: &image::RgbaImage,
                _: &[OcrLang],
            ) -> Result<Vec<super::super::ocr::OcrLine>, super::super::error::OcrError>
            {
                Ok(vec![super::super::ocr::OcrLine {
                    text: "read here".into(),
                    bbox: [0.1, 0.1, 0.9, 0.2],
                }])
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let page = |name: &str, body: &[u8], reader: Option<Arc<dyn OcrEngine>>| {
            std::fs::write(dir.path().join(name), body).unwrap();
            let path = ScopedPath::new(dir.path(), Path::new(name)).unwrap();
            let pool = HelperPool::new(test_command(), fast_limits());
            IsolatedParser::new(Kind::Pdf, pool, reader)
                .ocr_page(&path, 2)
                .unwrap()
                .unit
                .map(|u| (u.locator, u.text))
        };
        assert!(
            page("scan.pdf", b"x", Some(Arc::new(Fixed)))
                == Some((Locator::Page(2), "read here".into())),
            "the reader's text replaces a shorter text layer"
        );
        assert!(
            page(
                "text.pdf",
                b"a much longer text layer",
                Some(Arc::new(Fixed))
            )
            .is_none(),
            "a longer text layer stays"
        );
        assert!(
            page("helper.pdf", b"x", None) == Some((Locator::Page(1), "x".into())),
            "without a reader the helper reads the page"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_helper_can_neither_connect_nor_write_a_file() {
        let pool = HelperPool::new(test_command(), fast_limits());
        assert_eq!(parse(&pool, PROBE).unwrap(), "denied denied, denied denied");
    }

    #[cfg(target_os = "macos")]
    fn pool_at_home(home: &Path) -> Arc<HelperPool> {
        let mut cmd = test_command();
        cmd.envs.push(("HOME".into(), home.into()));
        HelperPool::new(cmd, fast_limits())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_helper_writes_only_its_own_model_cache_wherever_the_home_folder_is() {
        const MODELS: &str = "com.apple.e5rt.e5bundlecache";
        let dir = tempfile::tempdir().unwrap();
        // Characters that a sandbox profile would read as its own syntax.
        let home = dir.path().join(r#"a "b" (c) \d"#);
        let caches = home.join("Library/Caches");
        std::fs::create_dir_all(caches.join("com.example.other")).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&home, &link).unwrap();

        let exe = std::env::current_exe().unwrap();
        let exe = exe.file_name().unwrap().to_str().unwrap();
        let pool = pool_at_home(&link);
        let mkdir = |rel: &str| {
            let path = caches.join(rel);
            parse(&pool, &[MKDIR, path.to_str().unwrap().as_bytes()].concat()).unwrap()
        };
        for own in [exe, crate::brand::BUNDLE_ID] {
            assert_eq!(mkdir(own), "made", "{own}");
            assert_eq!(mkdir(&format!("{own}/{MODELS}")), "made", "{own}");
            assert_eq!(mkdir(&format!("{own}/{MODELS}/build")), "made", "{own}");
            assert_eq!(mkdir(&format!("{own}/WebKit")), "denied", "{own}");
            assert_eq!(mkdir(&format!("{own}.other")), "denied", "{own}");
        }
        for other in [
            "new",
            "com.example.other/new",
            &format!("com.example.other/{MODELS}"),
        ] {
            assert_eq!(mkdir(other), "denied", "{other}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_helper_without_a_home_folder_never_answers() {
        let dir = tempfile::tempdir().unwrap();
        let pool = pool_at_home(&dir.path().join("gone"));
        assert!(matches!(parse(&pool, b"one"), Err(ParseError::Crashed)));
    }

    /// Whether the ways to a socket other than `socket` are denied too.
    #[cfg(target_os = "linux")]
    fn other_sockets_denied() -> bool {
        let denied = |r: libc::c_long| {
            r < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
        };
        let mut pair = [0; 2];
        // An io_uring_params, 120 bytes.
        let mut ring = [0u32; 30];
        // SAFETY: each call writes only to the buffer it is given, which outlives it.
        unsafe {
            denied(libc::socketpair(libc::AF_UNIX, libc::SOCK_DGRAM, 0, pair.as_mut_ptr()).into())
                && denied(libc::syscall(
                    libc::SYS_io_uring_setup,
                    1,
                    ring.as_mut_ptr(),
                ))
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn no_thread_of_the_helper_can_open_a_socket() {
        let pool = HelperPool::new(test_command(), fast_limits());
        let probes = parse(&pool, PROBE).unwrap();
        assert!(
            probes.split(", ").all(|p| p.starts_with("denied ")),
            "{probes}"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_crash_leaves_no_core_dump() {
        // Where a dump goes is the machine's setting. The flag that stops every dump also hides
        // the process from its own user, which shows here.
        let pool = HelperPool::new(test_command(), fast_limits());
        assert_eq!(parse(&pool, b"one").unwrap(), "one");
        let pid = lock(&pool.idle)[0].watched.pid;
        assert!(std::fs::read_link(format!("/proc/{pid}/exe")).is_err());
    }

    #[test]
    fn a_helper_outlives_the_thread_that_started_it() {
        let pool = HelperPool::new(test_command(), fast_limits());
        let p = pool.clone();
        std::thread::spawn(move || parse(&p, b"one").unwrap())
            .join()
            .unwrap();
        let first = lock(&pool.idle)[0].watched.pid;
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(parse(&pool, b"two").unwrap(), "two");
        assert_eq!(lock(&pool.idle)[0].watched.pid, first);
    }

    #[test]
    fn a_missing_helper_binary_is_retryable_not_a_crash() {
        let cmd = HelperCommand {
            program: "/nonexistent/parse-helper".into(),
            args: Vec::new(),
            envs: Vec::new(),
        };
        let pool = HelperPool::new(cmd, fast_limits());
        assert!(matches!(
            parse(&pool, b"x"),
            Err(ParseError::HelperUnavailable(_))
        ));
    }

    #[test]
    fn concurrent_calls_each_get_their_own_helper() {
        let pool = HelperPool::new(test_command(), fast_limits());
        std::thread::scope(|s| {
            for i in 0..4 {
                let pool = &pool;
                s.spawn(move || {
                    let text = format!("file {i}");
                    assert_eq!(parse(pool, text.as_bytes()).unwrap(), text);
                });
            }
        });
        assert!(lock(&pool.idle).len() <= 4);
    }

    const PARENT_ENTRY: &str = "ingest::isolate::tests::test_parent_entry";

    /// Runs only as the parent in `a_helper_dies_with_its_parent`: starts a helper that hangs,
    /// prints its pid, and waits to be killed.
    #[test]
    fn test_parent_entry() {
        if std::env::var_os("LOCITE_TEST_PARENT").is_none() {
            return;
        }
        let pool = HelperPool::new(test_command(), Limits::default());
        let p = pool.clone();
        std::thread::spawn(move || parse(&p, SLEEP));
        for _ in 0..500 {
            if let Some(w) = lock(&pool.live).first().and_then(Weak::upgrade) {
                println!("HELPER_PID={}", w.pid);
                std::thread::sleep(Duration::from_secs(3600));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // No helper: exit, so the test fails instead of waiting.
        std::process::exit(1);
    }

    #[cfg(unix)]
    #[test]
    fn a_helper_dies_with_its_parent() {
        use std::io::BufRead;
        let mut parent = Command::new(std::env::current_exe().unwrap())
            .args([PARENT_ENTRY, "--exact", "--nocapture", "--test-threads=1"])
            .env("LOCITE_TEST_PARENT", "1")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(parent.stdout.take().unwrap());
        let pid: i32 = out
            .lines()
            .map_while(Result::ok)
            .find_map(|l| l.split("HELPER_PID=").nth(1).map(|p| p.parse().unwrap()))
            .unwrap();
        // Let the helper reach its request, where only the parent watch can end it.
        std::thread::sleep(Duration::from_millis(500));
        parent.kill().unwrap();
        parent.wait().unwrap();
        let t = Instant::now();
        // SAFETY: kill with signal 0 only checks that the pid exists.
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(
                t.elapsed() < Duration::from_secs(5),
                "helper outlived its parent"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
