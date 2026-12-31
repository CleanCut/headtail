use std::{
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use headtail::{errors::HeadTailError, headtail, opts::Opts};

const FOLLOW_TIMEOUT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(10);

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
