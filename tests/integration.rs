use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use tempfile::{NamedTempFile, TempDir};

fn number_of_input_lines() -> usize {
    let f = BufReader::new(File::open("tests/files/input.txt").unwrap());
    f.lines().count()
}

#[test]
fn help() {
    match Command::new(env!("CARGO_BIN_EXE_headtail"))
        .arg("-h")
        .output()
    {
        Ok(output) => {
            // debug_output(&output);
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(stdout.contains("Usage:"));
            assert!(stdout.contains("headtail"));
            assert!(stdout.contains("FILENAME"));
            assert!(stdout.contains("-H"));
            assert!(stdout.contains("-T"));
            assert!(stdout.contains("-f, --follow"));
            assert!(stdout.contains("-s, --sleep-interval"));
        }
        Err(e) => println!("Error: {}", e),
    }
}

#[test]
fn argless() {
    match Command::new(env!("CARGO_BIN_EXE_headtail"))
        .arg("tests/files/input.txt")
        .output()
    {
        Ok(output) => {
            // debug_output(&output);
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(stdout.contains("one\n"));
            assert!(stdout.contains("ten\n"));
            assert!(!stdout.contains("eleven\n"));
            assert!(!stdout.contains("twenty\n"));
            assert!(stdout.contains("thirty\n"));
        }
        Err(e) => println!("Error: {}", e),
    }
}

#[test]
fn head() {
    match Command::new(env!("CARGO_BIN_EXE_headtail"))
        .arg("tests/files/input.txt")
        .arg("-H")
        .arg("3")
        .arg("-T")
        .arg("0")
        .output()
    {
        Ok(output) => {
            // debug_output(&output);
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(stdout.contains("one\n"));
            assert!(stdout.contains("two\n"));
            assert!(stdout.contains("three\n"));
            assert!(!stdout.contains("four\n"));
            assert!(!stdout.contains("twenty\n"));
            assert!(!stdout.contains("thirty\n"));
        }
        Err(e) => println!("Error: {}", e),
    }
}

#[test]
fn tail() {
    match Command::new(env!("CARGO_BIN_EXE_headtail"))
        .arg("tests/files/input.txt")
        .arg("-H")
        .arg("0")
        .arg("-T")
        .arg("3")
        .output()
    {
        Ok(output) => {
            // debug_output(&output);
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(stdout.contains("twenty-eight\n"));
            assert!(stdout.contains("twenty-nine\n"));
            assert!(stdout.contains("thirty\n"));
            assert!(!stdout.contains("twenty-seven\n"));
            assert!(!stdout.contains("one\n"));
            assert!(!stdout.contains("ten\n"));
        }
        Err(e) => println!("Error: {}", e),
    }
}

#[test]
fn head_length_exceeds_file_length() {
    let expected_lines = number_of_input_lines();
    let head_lines = 64;
    assert!(expected_lines < head_lines, "Expected input file to have fewer than {} lines (otherwise this test doesn't test anything)", head_lines);

    match Command::new(env!("CARGO_BIN_EXE_headtail"))
        .arg("tests/files/input.txt")
        .arg("-H")
        .arg(head_lines.to_string())
        .arg("-T")
        .arg("0")
        .output()
    {
        Ok(output) => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let num_lines = stdout.lines().count();
            assert_eq!(num_lines, expected_lines);
        }
        Err(e) => println!("Error: {}", e),
    }
}

#[test]
fn tail_length_exceeds_file_length() {
    let expected_lines = number_of_input_lines();
    let tail_lines = 64;
    assert!(expected_lines < tail_lines, "Expected input file to have fewer than {} lines (otherwise this test doesn't test anything)", tail_lines);

    match Command::new(env!("CARGO_BIN_EXE_headtail"))
        .arg("tests/files/input.txt")
        .arg("-H")
        .arg("0")
        .arg("-T")
        .arg(tail_lines.to_string())
        .output()
    {
        Ok(output) => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let num_lines = stdout.lines().count();
            assert_eq!(num_lines, expected_lines);
        }
        Err(e) => println!("Error: {}", e),
    }
}

#[test]
fn overlapping_head_and_tail() {
    let expected_lines = number_of_input_lines();
    let head_lines = 20;
    let tail_lines = 20;
    assert!(expected_lines < head_lines + tail_lines, "Expected input file to have fewer than {} lines (otherwise this test doesn't test anything)", head_lines + tail_lines);

    match Command::new(env!("CARGO_BIN_EXE_headtail"))
        .arg("tests/files/input.txt")
        .arg("-H")
        .arg(head_lines.to_string())
        .arg("-T")
        .arg(tail_lines.to_string())
        .output()
    {
        Ok(output) => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let num_lines = stdout.lines().count();
            assert_eq!(num_lines, expected_lines);
        }
        Err(e) => println!("Error: {}", e),
    }
}

/// How long a test waits for the output it expects from a following headtail process.
/// File watcher notifications are asynchronous and can be delayed on a busy machine.
const FOLLOW_TIMEOUT: Duration = Duration::from_secs(10);
const FOLLOW_POLL_INTERVAL: Duration = Duration::from_millis(10);
/// How long headtail gets to install its file watcher after printing its initial output.
/// There is a window between reading the initial contents and starting the watcher in
/// which appended lines are missed (see the TODO in `headtail()`), so appending any
/// sooner makes these tests flaky. Every other wait below polls for the expected output.
const WATCHER_STARTUP_GRACE: Duration = Duration::from_millis(250);

/// A headtail process whose output is collected in temporary files, so that the test can
/// poll the output while the process keeps following the input file.
struct RunningHeadtail {
    child: Child,
    stdout_path: PathBuf,
    stderr_path: PathBuf,
    _capture_dir: TempDir,
}

impl RunningHeadtail {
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

    /// Wait until stdout is exactly `expected`, and fail with the process diagnostics if
    /// it exits or the timeout expires first.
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
            thread::sleep(FOLLOW_POLL_INTERVAL);
        }
    }

    /// Check that headtail is still following, then terminate it.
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

impl Drop for RunningHeadtail {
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

/// Spawn headtail on `input`, wait for its initial `output`, and give it a moment to
/// start its file watcher before the test appends anything.
fn start_following(input: &Path, args: &[&str], output: &str) -> RunningHeadtail {
    let mut headtail = RunningHeadtail::spawn(input, args);
    headtail.wait_for_stdout(output);
    thread::sleep(WATCHER_STARTUP_GRACE);
    headtail
}

#[test]
fn follow_prints_lines_appended_to_file() {
    let dir = tempfile::tempdir().expect("failed to create temp dir");
    let input = dir.path().join("follow.txt");
    std::fs::write(&input, "first\nsecond\n").expect("failed to write input file");
    let mut headtail = start_following(&input, &["--follow"], "first\nsecond\n");

    append_to_file(&input, "third\n");
    headtail.wait_for_stdout("first\nsecond\nthird\n");
    append_to_file(&input, "fourth\n");
    headtail.wait_for_stdout("first\nsecond\nthird\nfourth\n");
    headtail.stop();
}

#[test]
fn follow_with_head_tail_and_separator() {
    let dir = tempfile::tempdir().expect("failed to create temp dir");
    let input = dir.path().join("follow.txt");
    std::fs::write(&input, "one\ntwo\nthree\nfour\nfive\nsix\n")
        .expect("failed to write input file");
    let initial = "one\ntwo\n[... 2 line(s) omitted ...]\nfive\nsix\n";
    let mut headtail = start_following(&input, &["-f", "-H", "2", "-T", "2"], initial);

    append_to_file(&input, "seven\n");
    let after_seven = format!("{initial}seven\n");
    headtail.wait_for_stdout(&after_seven);
    append_to_file(&input, "eight\n");
    headtail.wait_for_stdout(&format!("{after_seven}eight\n"));
    headtail.stop();
}

#[test]
fn follow_accepts_sleep_interval() {
    // Native file watchers are event driven; the sleep interval only configures the
    // polling fallback. These runs check that both spellings are accepted and that
    // following still prints appended lines.
    for args in [
        &["-f", "-s", "0.01"][..],
        &["--follow", "--sleep-interval", "0.05"][..],
    ] {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let input = dir.path().join("follow.txt");
        std::fs::write(&input, "before\n").expect("failed to write input file");
        let mut headtail = start_following(&input, args, "before\n");
        append_to_file(&input, "after\n");
        headtail.wait_for_stdout("before\nafter\n");
        headtail.stop();
    }
}

#[test]
#[cfg_attr(
    target_os = "linux",
    ignore = "inotify watches the original inode, so recreating the file emits no event"
)]
fn follow_detects_recreation() {
    let dir = tempfile::tempdir().expect("failed to create temp dir");
    let input = dir.path().join("recreated.txt");
    std::fs::write(&input, "first file\n").expect("failed to write input file");
    let mut headtail = start_following(&input, &["--follow"], "first file\n");

    std::fs::remove_file(&input).expect("failed to remove followed file");
    std::fs::write(&input, "second file\n").expect("failed to recreate followed file");

    headtail.wait_for_stdout("first file\nsecond file\n");
    headtail.stop();
}

fn headtail_output(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_headtail"))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("failed to run headtail")
}

fn headtail_with_stdin(args: &[&str], input: &[u8]) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_headtail"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn headtail");
    child
        .stdin
        .take()
        .expect("stdin was not piped")
        .write_all(input)
        .expect("failed to write stdin");
    child
        .wait_with_output()
        .expect("failed to wait for headtail")
}

fn output_lines(output: &std::process::Output) -> Vec<String> {
    assert!(output.status.success(), "headtail failed: {output:?}");
    String::from_utf8(output.stdout.clone())
        .expect("stdout should be UTF-8")
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn default_separator_between_head_and_tail() {
    let output = headtail_output(&["tests/files/input.txt"]);
    let lines = output_lines(&output);
    assert_eq!(lines.len(), 21);
    assert_eq!(lines[0], "one");
    assert_eq!(lines[9], "ten");
    assert_eq!(lines[10], "[... 10 line(s) omitted ...]");
    assert_eq!(lines[11], "twenty-one");
    assert_eq!(lines[20], "thirty");
    assert!(!lines.iter().any(|line| line == "eleven"));
}

#[test]
fn no_separator_when_nothing_is_omitted() {
    // The input has 30 lines. In each case every line is displayed exactly
    // once, so there is no gap for a separator to mark.
    for (head, tail) in [("10", "20"), ("15", "15"), ("20", "20"), ("30", "10")] {
        let args = ["tests/files/input.txt", "-H", head, "-T", tail];
        let lines = output_lines(&headtail_output(&args));
        assert_eq!(
            lines.len(),
            30,
            "unexpected line count for -H {head} -T {tail}"
        );
        assert!(
            !lines.iter().any(|line| line.starts_with("[...")),
            "separator shown for -H {head} -T {tail}"
        );
        assert_eq!(lines[0], "one");
        assert_eq!(lines[29], "thirty");
    }
}

#[test]
fn no_separator_for_empty_input() {
    let output = headtail_with_stdin(&[], b"");
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
}

#[test]
fn separator_marks_lines_omitted_from_only_head_or_tail() {
    for (head, tail, expected) in [
        (
            "2",
            "0",
            &["one", "two", "[... 28 line(s) omitted ...]"][..],
        ),
        (
            "0",
            "2",
            &["[... 28 line(s) omitted ...]", "twenty-nine", "thirty"],
        ),
        ("0", "0", &["[... 30 line(s) omitted ...]"]),
    ] {
        let output = headtail_output(&["tests/files/input.txt", "-H", head, "-T", tail]);
        assert_eq!(output_lines(&output), expected, "-H {head} -T {tail}");
    }
}

#[test]
fn separator_flag_turns_the_separator_on_or_off() {
    // The filename follows a bare `-S`, which must not take it as its value.
    let omitted: &[&str] = &["[... 10 line(s) omitted ...]"];
    for (flags, separator) in [
        (&["-S"][..], omitted),
        (&["--separator=true"], omitted),
        (&["--separator=false"], &[]),
        // The last one wins, so a flag can override one from a shell alias.
        (&["--separator=false", "-S"], omitted),
    ] {
        let lines = output_lines(&headtail_output(
            &[flags, &["tests/files/input.txt"]].concat(),
        ));
        assert_eq!(&lines[10..lines.len() - 10], separator, "{flags:?}");
        assert_eq!(lines[9], "ten", "{flags:?}");
        assert_eq!(lines[lines.len() - 10], "twenty-one", "{flags:?}");
    }
}

#[test]
fn separator_matches_input_line_endings() {
    // The last line of some inputs is unterminated, so it doesn't show which line ending they use.
    let cases = [
        (
            "one\ntwo\nthree\nfour\nfive\n",
            ["-H2", "-T2"],
            "one\ntwo\n[... 1 line(s) omitted ...]\nfour\nfive\n",
        ),
        (
            "one\r\ntwo\r\nthree\r\nfour\r\nfive\r\n",
            ["-H2", "-T2"],
            "one\r\ntwo\r\n[... 1 line(s) omitted ...]\r\nfour\r\nfive\r\n",
        ),
        (
            "one\ntwo\nthree\nfour\nfive",
            ["-H2", "-T1"],
            "one\ntwo\n[... 2 line(s) omitted ...]\nfive",
        ),
        (
            "one\r\ntwo\r\nthree\r\nfour\r\nfive",
            ["-H2", "-T1"],
            "one\r\ntwo\r\n[... 2 line(s) omitted ...]\r\nfive",
        ),
        (
            "one\r\ntwo\r\nthree\r\nfour\r\nfive",
            ["-H0", "-T1"],
            "[... 4 line(s) omitted ...]\r\nfive",
        ),
        (
            "one\r\ntwo\r\nthree\r\nfour\r\nfive",
            ["-H2", "-T0"],
            "one\r\ntwo\r\n[... 3 line(s) omitted ...]\r\n",
        ),
    ];

    for (input, args, expected) in cases {
        let output = headtail_with_stdin(&args, input.as_bytes());
        assert!(output.status.success(), "headtail failed for {input:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
    }
}

#[test]
fn separator_is_written_to_outfile() {
    let outfile = NamedTempFile::new().expect("failed to create temp file");
    let output = headtail_output(&[
        "tests/files/input.txt",
        "-o",
        outfile.path().to_str().expect("temp path should be UTF-8"),
    ]);
    assert!(output.status.success());
    assert!(output.stdout.is_empty());

    let contents = std::fs::read_to_string(outfile.path()).expect("failed to read outfile");
    let lines: Vec<&str> = contents.lines().collect();
    assert_eq!(lines.len(), 21);
    assert_eq!(lines[0], "one");
    assert_eq!(lines[10], "[... 10 line(s) omitted ...]");
    assert_eq!(lines[20], "thirty");
}
