//! Runs the programs of the AI providers, and makes sure that nothing of them stays behind.

use std::{
    ffi::OsString,
    io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    sync::Arc,
    time::Duration,
};

use rustix::process::{Pid, Signal, kill_process_group};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines, Take},
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command},
    sync::{Mutex, OwnedMutexGuard, OwnedSemaphorePermit, oneshot},
    task::JoinHandle,
};

/// In bytes. Far above any answer: `codex debug models` prints half a megabyte.
const MAX_OUTPUT: u64 = 8_000_000;
/// How much of what a program writes to stderr is kept, to show it to the user.
const MAX_ERRORS: usize = 2_000;
/// How long a program may take to stop. One that is killed while it renews its sign-in could lose it.
pub const GRACE: Duration = Duration::from_secs(2);

/// Everything the programs get to see of Piggy's environment. It is a list of what they may have,
/// because dozens of variables switch them to an API key, a cloud or another server.
const ENVIRONMENT: &[&str] = &[
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "TZ",
    "TMPDIR",
    // Where their configuration and their sign-in are.
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "XDG_CACHE_HOME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    // The keyring of a Linux desktop.
    "DBUS_SESSION_BUS_ADDRESS",
    "XDG_RUNTIME_DIR",
    // The way to the internet.
    "ALL_PROXY",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "NO_PROXY",
    "all_proxy",
    "https_proxy",
    "http_proxy",
    "no_proxy",
    "CODEX_CA_CERTIFICATE",
    "NODE_EXTRA_CA_CERTS",
    "SSL_CERT_DIR",
    "SSL_CERT_FILE",
];

/// Where installers put programs, in the home directory and outside of it. A service often has a `PATH`
/// without them.
const USUAL_PLACES: &[&str] = &[
    ".local/bin",
    ".bun/bin",
    ".npm-global/bin",
    ".volta/bin",
    "/usr/local/bin",
    "/opt/homebrew/bin",
];

/// Finds a program, unless the user configured its path.
pub fn find(name: &str, configured: Option<&Path>) -> Option<PathBuf> {
    let candidates: Vec<PathBuf> = match configured {
        Some(path) => vec![path.to_owned()],
        None => search_path().iter().map(|dir| dir.join(name)).collect(),
    };
    let found = candidates.into_iter().find(|path| {
        let metadata = path.metadata();
        metadata.is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
    })?;
    // It runs in another directory.
    std::path::absolute(found).ok()
}

fn search_path() -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::home_dir().unwrap_or_default();
    // Joining an absolute path replaces the home directory.
    let usual = USUAL_PLACES.iter().map(|place| home.join(place));
    std::env::split_paths(&path).chain(usual).collect()
}

/// The directory of one run. It is deleted, and the next run may start, when the last program has ended.
pub struct Workspace {
    dir: TempDir,
    /// Held by the program that runs, so that the next one starts only after it has ended.
    running: Arc<Mutex<()>>,
    _turn: OwnedSemaphorePermit,
}

impl Workspace {
    pub fn new(turn: OwnedSemaphorePermit) -> io::Result<Arc<Self>> {
        // Not in the data directory: programs look for instructions in the directories above theirs.
        let dir = tempfile::Builder::new().prefix("piggy-ai-").tempdir()?;
        std::fs::create_dir(dir.path().join("empty"))?;
        Ok(Arc::new(Self {
            dir,
            running: Arc::default(),
            _turn: turn,
        }))
    }

    /// Where the programs run.
    fn empty_dir(&self) -> PathBuf {
        self.dir.path().join("empty")
    }

    pub fn write(&self, name: &str, content: impl AsRef<[u8]>) -> io::Result<PathBuf> {
        let path = self.dir.path().join(name);
        std::fs::write(&path, content)?;
        Ok(path)
    }
}

/// A running program. It is stopped when this is dropped, together with all programs that it started.
pub struct Process {
    stdin: Option<ChildStdin>,
    stdout: Lines<BufReader<Take<ChildStdout>>>,
    errors: JoinHandle<String>,
    exited: oneshot::Receiver<ExitStatus>,
    _stop: oneshot::Sender<()>,
}

pub struct Output {
    pub success: bool,
    pub stdout: String,
    pub errors: String,
}

impl Process {
    pub async fn start(
        workspace: &Arc<Workspace>,
        program: &Path,
        args: &[OsString],
        environment: &[(&str, &str)],
    ) -> io::Result<Self> {
        let running = workspace.running.clone().lock_owned().await;
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(workspace.empty_dir())
            .env_clear()
            .envs(
                ENVIRONMENT
                    .iter()
                    .filter_map(|name| Some((name, std::env::var_os(name)?))),
            )
            .envs(environment.iter().copied())
            // Programs from npm start with `env node`.
            .env(
                "PATH",
                std::env::join_paths(search_path()).unwrap_or_default(),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        if let Some(home) = std::env::home_dir() {
            command.env("HOME", home);
        }
        let mut child = command.spawn()?;
        let group = Group(child.id().and_then(|id| Pid::from_raw(id.cast_signed())));
        let (stop, stopped) = oneshot::channel();
        let (exit, exited) = oneshot::channel();
        let process = Self {
            stdin: child.stdin.take(),
            stdout: BufReader::new(piped(child.stdout.take()).take(MAX_OUTPUT)).lines(),
            errors: tokio::spawn(end_of(piped(child.stderr.take()))),
            exited,
            _stop: stop,
        };
        let lifetime = (workspace.clone(), running);
        tokio::spawn(watch(lifetime, child, group, stopped, exit));
        Ok(process)
    }

    /// Runs a program that needs no input.
    pub async fn output(
        workspace: &Arc<Workspace>,
        program: &Path,
        args: &[&str],
    ) -> io::Result<Output> {
        let args: Vec<OsString> = args.iter().map(Into::into).collect();
        let mut process = Self::start(workspace, program, &args, &[]).await?;
        process.close_input();
        let mut stdout = String::new();
        while let Some(line) = process.next_line().await? {
            stdout.push_str(&line);
            stdout.push('\n');
        }
        let (success, errors) = process.finish().await;
        Ok(Output {
            success,
            stdout,
            errors,
        })
    }

    /// Does not report that the program stopped reading: what it printed says why.
    pub async fn write(&mut self, bytes: &[u8]) {
        if let Some(stdin) = &mut self.stdin
            && stdin.write_all(bytes).await.is_err()
        {
            self.close_input();
        }
    }

    pub fn close_input(&mut self) {
        self.stdin = None;
    }

    pub async fn next_line(&mut self) -> io::Result<Option<String>> {
        self.stdout.next_line().await
    }

    /// Waits for the end. Returns whether it went well, and the end of what the program wrote to stderr.
    pub async fn finish(self) -> (bool, String) {
        // Otherwise a program that reads or prints more than we want would wait for us forever.
        drop((self.stdin, self.stdout));
        let success = self.exited.await.is_ok_and(|status| status.success());
        (success, self.errors.await.unwrap_or_default())
    }
}

fn piped<T>(pipe: Option<T>) -> T {
    pipe.expect("the program was started with pipes")
}

/// The programs that a program started, and itself. They are killed when this is dropped.
struct Group(Option<Pid>);

impl Group {
    fn send(&self, signal: Signal) {
        if let Some(pid) = self.0 {
            // Fails when nobody is left.
            let _ = kill_process_group(pid, signal);
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.send(Signal::KILL);
    }
}

/// Keeps everything that must outlive the program. When Piggy stops, the runtime drops this too.
async fn watch(
    // In this order, because the last one is dropped first.
    _lifetime: (Arc<Workspace>, OwnedMutexGuard<()>),
    mut child: Child,
    group: Group,
    stopped: oneshot::Receiver<()>,
    exit: oneshot::Sender<ExitStatus>,
) {
    let status = tokio::select! {
        status = child.wait() => status,
        _ = stopped => {
            group.send(Signal::TERM);
            let _ = tokio::time::timeout(GRACE, child.wait()).await;
            return;
        }
    };
    // First, so that a program it left behind cannot keep the pipes open.
    drop(group);
    if let Ok(status) = status {
        let _ = exit.send(status);
    }
}

async fn end_of(mut stderr: ChildStderr) -> String {
    let mut end = Vec::new();
    let mut chunk = [0; 1024];
    while let Ok(length @ 1..) = stderr.read(&mut chunk).await {
        end.extend_from_slice(&chunk[..length]);
        end.drain(..end.len().saturating_sub(MAX_ERRORS));
    }
    String::from_utf8_lossy(&end).trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_configured_program_can_have_a_relative_path() {
        let found = find("claude", Some(Path::new("src/tests/program.sh"))).unwrap();
        assert!(found.is_absolute() && found.exists(), "{found:?}");
        assert_eq!(find("claude", Some(Path::new("src/tests/ai.rs"))), None);
    }
}
