use std::{
    fs::{File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use headtail::{errors::HeadTailError, headtail, opts::Opts};
use tempfile::TempDir;

const FOLLOW_TIMEOUT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(10);
/// How long headtail gets to install its file watcher after printing its initial output.
const WATCHER_STARTUP_GRACE: Duration = Duration::from_millis(500);

/// Run headtail like a user would, but never let a regression that accepts an invalid interval
/// (and then follows the file forever) hang the test suite.
fn run(args: &[String], timeout: Duration) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_headtail"))
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn headtail");
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait().expect("failed to check headtail status") {
            Some(_) => {
                return child
                    .wait_with_output()
                    .expect("failed to collect headtail output")
            }
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let output = child
                    .wait_with_output()
                    .expect("failed to collect headtail output");
                panic!(
                    "headtail {args:?} did not exit within {timeout:?}; stdout was {:?}; stderr was {:?}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            None => thread::sleep(POLL_INTERVAL),
        }
    }
}

#[test]
fn invalid_sleep_intervals_are_rejected_without_panicking() {
    // clap used to accept the numeric values here apart from space-separated negatives. With
    // --follow and a file, negative and non-finite values then made Duration::from_secs_f64 panic
    // in headtail, while values that converted to a zero-length duration polled without sleeping.
    let cases: &[(&[&str], &str)] = &[
        (&["--sleep-interval=-1"], "greater than 0"),
        (&["-s", "-1"], "greater than 0"),
        (&["--sleep-interval", "-0.5"], "greater than 0"),
        (&["-s", "-0"], "greater than 0"),
        (&["--sleep-interval=0"], "greater than 0"),
        (&["-s", "0"], "greater than 0"),
        (&["--sleep-interval=NaN"], "finite"),
        (&["-s", "NaN"], "finite"),
        (&["--sleep-interval=inf"], "finite"),
        (&["-s", "inf"], "finite"),
        (&["--sleep-interval=-inf"], "finite"),
        (&["--sleep-interval=1e300"], "too large"),
        (&["-s", "1e300"], "too large"),
        (&["--sleep-interval=1e-300"], "at least 1 nanosecond"),
        (&["-s", "1e-300"], "at least 1 nanosecond"),
        (&["--sleep-interval=abc"], "number"),
    ];

    for (flags, reason) in cases {
        let args: Vec<String> = ["tests/files/input.txt", "--follow"]
            .into_iter()
            .chain(flags.iter().copied())
            .map(str::to_owned)
            .collect();
        let output = run(&args, FOLLOW_TIMEOUT);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {stderr}");
        assert!(
            output.stdout.is_empty(),
            "{args:?} was rejected only after writing output: {:?}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert!(stderr.contains("sleep-interval"), "{args:?}: {stderr}");
        assert!(stderr.contains(reason), "{args:?}: {stderr}");
        assert!(!stderr.contains("panicked"), "{args:?}: {stderr}");
    }
}

#[test]
fn help_documents_the_sleep_interval_and_its_default() {
    let output = run(&["-h".to_owned()], FOLLOW_TIMEOUT);
    assert!(output.status.success());
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(help.contains("-s, --sleep-interval"));
    assert!(help.contains("finite number greater than 0"));
    assert!(help.contains("[default: 0.025]"));
}

#[test]
fn library_callers_get_an_error_for_invalid_sleep_intervals() {
    for seconds in [-1.0, 0.0, f64::NAN, f64::INFINITY, 1e300, 1e-300] {
        let opts = Opts {
            filename: Some("tests/files/input.txt".to_owned()),
            head: 10,
            tail: 10,
            follow: true,
            sleep_interval: seconds,
            outfile: None,
            separator: true,
        };
        let result = headtail(&opts);
        match result {
            Err(HeadTailError::InvalidSleepInterval(value))
                if value.to_bits() == seconds.to_bits() => {}
            other => panic!("sleep_interval {seconds:?} should be rejected, got {other:?}"),
        }
    }
}

/// A headtail process whose output is captured in files so the test can poll it while the
/// process keeps following the input file.
struct FollowingHeadtail {
    child: Child,
    stdout_path: PathBuf,
    stderr_path: PathBuf,
    _capture_dir: TempDir,
}

impl FollowingHeadtail {
    fn spawn(input: &Path, args: &[&str]) -> Self {
        let capture_dir =
            tempfile::tempdir().expect("failed to create a directory for headtail output");
        let stdout_path = capture_dir.path().join("stdout");
        let stderr_path = capture_dir.path().join("stderr");
        let child = Command::new(env!("CARGO_BIN_EXE_headtail"))
            .arg(input)
            .args(args)
            .stdin(Stdio::null())
            .stdout(File::create(&stdout_path).expect("failed to create stdout file"))
            .stderr(File::create(&stderr_path).expect("failed to create stderr file"))
            .spawn()
            .expect("failed to spawn headtail");
        Self {
            child,
            stdout_path,
            stderr_path,
            _capture_dir: capture_dir,
        }
    }

    fn stdout(&self) -> String {
        std::fs::read_to_string(&self.stdout_path).unwrap_or_default()
    }

    fn stderr(&self) -> String {
        std::fs::read_to_string(&self.stderr_path).unwrap_or_default()
    }

    fn wait_for_stdout(&mut self, expected: &str) {
        let deadline = Instant::now() + FOLLOW_TIMEOUT;
        loop {
            let actual = self.stdout();
            if actual == expected {
                return;
            }
            if let Some(status) = self
                .child
                .try_wait()
                .expect("failed to check whether headtail is still running")
            {
                panic!(
                    "headtail exited with {status} before its output became {expected:?}; \
                     output was {actual:?}; stderr was {:?}",
                    self.stderr()
                );
            }
            if Instant::now() >= deadline {
                panic!(
                    "timed out after {FOLLOW_TIMEOUT:?} waiting for headtail output \
                     {expected:?}; output was {actual:?}; stderr was {:?}",
                    self.stderr()
                );
            }
            thread::sleep(POLL_INTERVAL);
        }
    }

    fn stop(mut self) {
        if let Some(status) = self
            .child
            .try_wait()
            .expect("failed to check whether headtail is still running")
        {
            panic!(
                "headtail exited with {status} while it should still have been following; \
                 output was {:?}; stderr was {:?}",
                self.stdout(),
                self.stderr()
            );
        }
        self.child.kill().expect("failed to kill headtail");
        let _ = self.child.wait();
    }
}

impl Drop for FollowingHeadtail {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn append_to_file(path: &Path, contents: &str) {
    let mut file = OpenOptions::new()
        .append(true)
        .open(path)
        .expect("failed to open the followed file for appending");
    file.write_all(contents.as_bytes())
        .expect("failed to append to the followed file");
    file.flush().expect("failed to flush the appended data");
}

#[test]
fn follow_works_with_default_and_valid_decimal_sleep_intervals() {
    let cases: &[&[&str]] = &[
        &["-f"],
        &["--follow"],
        &["-f", "-s", "0.01"],
        &["--follow", "--sleep-interval", "0.05"],
        &["--follow", "--sleep-interval=1.5"],
    ];

    for args in cases {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let input = dir.path().join("follow.txt");
        std::fs::write(&input, "before\n").expect("failed to write input file");
        let mut headtail = FollowingHeadtail::spawn(&input, args);
        headtail.wait_for_stdout("before\n");
        thread::sleep(WATCHER_STARTUP_GRACE);
        append_to_file(&input, "after\n");
        headtail.wait_for_stdout("before\nafter\n");
        headtail.stop();
    }
}
