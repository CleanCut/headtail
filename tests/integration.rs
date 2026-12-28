use std::fs::File;
use std::io::{BufRead, BufReader, Result, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use tempfile::NamedTempFile;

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

// TODO: Add test for -f/--follow

#[test]
fn follow_detects_recreation() -> Result<()> {
    if let Ok(ci_var) = std::env::var("CI") {
        if !ci_var.is_empty() && cfg!(target_os = "linux") {
            eprintln!("WARNING: Ignoring follow_detects_recreation test on Linux CI since this feature doesn't work with the fallback polling strategy.");
            return Ok(());
        }
    }
    let wait_duration = Duration::from_millis(125); // 5 times higher than minimum required for my machine - cleancut
    let first_file_contents = "first file\n";
    let second_file_contents = "second file\n";

    // create a temporary file
    let just_for_name_file = NamedTempFile::new()?;
    let tmpfilename = just_for_name_file.path().to_owned();
    drop(just_for_name_file);
    // give filesystem time to really delete the file
    std::thread::sleep(wait_duration);

    let mut tmpfile = File::create(&tmpfilename)?;
    write!(tmpfile, "{}", first_file_contents)?;
    let _ = tmpfile.flush();
    drop(tmpfile);

    // give filesystem time to write file contents and close file
    std::thread::sleep(wait_duration);

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_headtail"))
        .arg(&tmpfilename)
        .arg("--follow")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    // Give headtail sufficient time to open the file and read it
    std::thread::sleep(wait_duration);

    // give filesystem time to really delete the file
    std::fs::remove_file(&tmpfilename)?;

    std::thread::sleep(wait_duration);

    let mut newfile = File::create(&tmpfilename)?;
    write!(newfile, "{}", second_file_contents)?;
    let _ = newfile.flush();
    drop(newfile);

    // give filesystem time to write file contents and close file
    std::thread::sleep(wait_duration);

    cmd.kill()?;

    match cmd.wait_with_output() {
        Ok(output) => {
            println!(
                "stderr was: `{}`",
                String::from_utf8_lossy(&output.stderr).to_string()
            );
            let stdout = String::from_utf8_lossy(&output.stdout).to_string();
            let mut combined = first_file_contents.to_owned();
            combined.push_str(second_file_contents);
            assert_eq!(combined, stdout);
        }
        Err(e) => println!("Error: {}", e),
    }
    Ok(())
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

fn headtail_with_file(path: &Path, args: &[&str]) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_headtail"));
    command.arg(path);
    command.args(args);
    command.stdin(Stdio::null());
    command.output().expect("failed to run headtail")
}

fn temp_file_with(contents: &str) -> NamedTempFile {
    let mut file = NamedTempFile::new().expect("failed to create temp file");
    file.write_all(contents.as_bytes())
        .expect("failed to write temp file");
    file.flush().expect("failed to flush temp file");
    file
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
    assert_eq!(lines[10], "...");
    assert_eq!(lines[11], "twenty-one");
    assert_eq!(lines[20], "thirty");
    assert!(!lines.iter().any(|line| line == "eleven"));
}

#[test]
fn no_separator_when_nothing_is_omitted() {
    // The input has 30 lines. In each case every line is displayed exactly
    // once, so there is no gap that could be marked with an ellipsis.
    for (head, tail) in [("10", "20"), ("15", "15"), ("20", "20"), ("30", "10")] {
        let args = ["tests/files/input.txt", "-H", head, "-T", tail];
        let lines = output_lines(&headtail_output(&args));
        assert_eq!(
            lines.len(),
            30,
            "unexpected line count for -H {head} -T {tail}"
        );
        assert!(
            !lines.iter().any(|line| line == "..."),
            "separator shown for -H {head} -T {tail}"
        );
        assert_eq!(lines[0], "one");
        assert_eq!(lines[29], "thirty");

        let detailed = output_lines(&headtail_output(&[&args[..], &["-S"]].concat()));
        assert_eq!(detailed, lines, "-S changed -H {head} -T {tail}");
    }

    // A 20-line input with head + tail exactly covering it (10 + 10).
    let input: String = (1..=20).map(|n| format!("line {n}\n")).collect();
    let file = temp_file_with(&input);
    let output = headtail_with_file(file.path(), &["-H", "10", "-T", "10"]);
    let lines = output_lines(&output);
    assert_eq!(lines.len(), 20);
    assert!(!lines.iter().any(|line| line == "..."));
    assert_eq!(lines[9], "line 10");
    assert_eq!(lines[10], "line 11");
}

#[test]
fn separator_when_exactly_one_line_is_omitted() {
    // 30 lines = 10 head lines + 1 omitted line ("eleven") + 19 tail lines.
    let output = headtail_output(&["tests/files/input.txt", "-H", "10", "-T", "19"]);
    let lines = output_lines(&output);
    assert_eq!(lines.len(), 30);
    assert_eq!(lines[9], "ten");
    assert_eq!(lines[10], "...");
    assert_eq!(lines[11], "twelve");
    assert_eq!(lines[29], "thirty");
    assert!(!lines.iter().any(|line| line == "eleven"));
}

#[test]
fn no_separator_for_empty_input() {
    for args in [vec![], vec!["-S"]] {
        let output = headtail_with_stdin(&args, b"");
        assert!(output.status.success());
        assert!(output.stdout.is_empty(), "unexpected output for {args:?}");

        let file = temp_file_with("");
        let output = headtail_with_file(file.path(), &args);
        assert!(output.status.success());
        assert!(output.stdout.is_empty(), "unexpected output for {args:?}");
    }
}

#[test]
fn no_separator_with_head_only() {
    for args in [
        vec!["tests/files/input.txt", "-T", "0"],
        vec!["tests/files/input.txt", "-T", "0", "-S"],
    ] {
        let output = headtail_output(&args);
        let lines = output_lines(&output);
        assert_eq!(lines.len(), 10, "unexpected line count for {args:?}");
        assert!(
            !lines
                .iter()
                .any(|line| line == "..." || line.starts_with("[...")),
            "separator shown for {args:?}"
        );
        assert_eq!(lines[0], "one");
        assert_eq!(lines[9], "ten");
    }
}

#[test]
fn no_separator_with_tail_only() {
    for args in [
        vec!["tests/files/input.txt", "-H", "0", "-T", "5"],
        vec!["tests/files/input.txt", "-H", "0", "-T", "5", "-S"],
    ] {
        let output = headtail_output(&args);
        let lines = output_lines(&output);
        assert_eq!(lines.len(), 5, "unexpected line count for {args:?}");
        assert!(
            !lines
                .iter()
                .any(|line| line == "..." || line.starts_with("[...")),
            "separator shown for {args:?}"
        );
        assert_eq!(lines[0], "twenty-six");
        assert_eq!(lines[4], "thirty");
    }
}

#[test]
fn separator_flag_selects_the_separator() {
    // The filename follows a bare `-S`, which must not take it as its value.
    for (flag, separator) in [
        ("-S", Some("[... 10 line(s) omitted ...]")),
        ("--separator=count", Some("[... 10 line(s) omitted ...]")),
        ("--separator=ellipsis", Some("...")),
        ("--separator=none", None),
    ] {
        let lines = output_lines(&headtail_output(&[flag, "tests/files/input.txt"]));
        let between: Vec<&str> = lines[10..lines.len() - 10]
            .iter()
            .map(String::as_str)
            .collect();
        assert_eq!(between, Vec::from_iter(separator), "{flag}");
        assert_eq!(lines[9], "ten", "{flag}");
        assert_eq!(lines[lines.len() - 10], "twenty-one", "{flag}");
    }
}

#[test]
fn separator_matches_input_line_endings() {
    let cases = [
        (
            "LF",
            "one\ntwo\nthree\nfour\nfive\nsix\n",
            "one\ntwo\n...\nfive\nsix\n",
            "one\ntwo\n[... 2 line(s) omitted ...]\nfive\nsix\n",
        ),
        (
            "CRLF",
            "one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\n",
            "one\r\ntwo\r\n...\r\nfive\r\nsix\r\n",
            "one\r\ntwo\r\n[... 2 line(s) omitted ...]\r\nfive\r\nsix\r\n",
        ),
    ];

    for (name, input, expected, expected_detailed) in cases {
        let file = temp_file_with(input);

        let output = headtail_with_file(file.path(), &["-H", "2", "-T", "2"]);
        assert!(output.status.success(), "{name}: headtail failed");
        assert_eq!(
            output.stdout,
            expected.as_bytes(),
            "{name}: default separator"
        );

        let output = headtail_with_file(file.path(), &["-H", "2", "-T", "2", "-S"]);
        assert!(output.status.success(), "{name}: headtail failed");
        assert_eq!(
            output.stdout,
            expected_detailed.as_bytes(),
            "{name}: detailed separator"
        );
    }
}

#[test]
fn separator_preserves_missing_final_newline() {
    let cases = [
        (
            "LF, tail 2",
            "one\ntwo\nthree\nfour\nfive\nsix",
            "2",
            "one\ntwo\n...\nfive\nsix",
        ),
        (
            "LF, tail 1",
            "one\ntwo\nthree\nfour\nfive\nsix",
            "1",
            "one\ntwo\n...\nsix",
        ),
        (
            "CRLF, tail 2",
            "one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix",
            "2",
            "one\r\ntwo\r\n...\r\nfive\r\nsix",
        ),
        (
            "CRLF, tail 1",
            "one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix",
            "1",
            "one\r\ntwo\r\n...\r\nsix",
        ),
    ];

    for (name, input, tail, expected) in cases {
        let file = temp_file_with(input);
        let output = headtail_with_file(file.path(), &["-H", "2", "-T", tail]);
        assert!(output.status.success(), "{name}: headtail failed");
        assert_eq!(output.stdout, expected.as_bytes(), "{name}");
    }
}

#[test]
fn separator_works_with_stdin_and_piped_stdout() {
    let output = headtail_with_stdin(&["-H", "2", "-T", "2"], b"one\ntwo\nthree\nfour\nfive\n");
    let lines = output_lines(&output);
    assert_eq!(lines, vec!["one", "two", "...", "four", "five"]);

    let output = headtail_with_stdin(
        &["-H", "2", "-T", "2"],
        b"one\r\ntwo\r\nthree\r\nfour\r\nfive\r\n",
    );
    let stdout = String::from_utf8(output.stdout).expect("stdout should be UTF-8");
    assert_eq!(stdout, "one\r\ntwo\r\n...\r\nfour\r\nfive\r\n");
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
    assert_eq!(lines[10], "...");
    assert_eq!(lines[20], "thirty");
}
