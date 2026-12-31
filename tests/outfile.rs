use std::io::Result;
use std::process::Command;

#[test]
fn outfile_truncates_existing_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("input.txt");
    let output = dir.path().join("output.txt");
    // Head and tail together cover all five lines, so no separator is inserted.
    std::fs::write(&input, "one\ntwo\nthree\nfour\nfive\n")?;
    std::fs::write(&output, "stale line\n".repeat(100))?;

    let result = Command::new(env!("CARGO_BIN_EXE_headtail"))
        .arg(&input)
        .args(["-H", "2", "-T", "3"])
        .arg("-o")
        .arg(&output)
        .output()?;

    assert!(
        result.status.success(),
        "headtail failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(result.stdout.is_empty());
    assert_eq!(
        std::fs::read_to_string(&output)?,
        "one\ntwo\nthree\nfour\nfive\n"
    );
    Ok(())
}

#[test]
fn outfile_creates_missing_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("input.txt");
    let output = dir.path().join("new-output.txt");
    std::fs::write(&input, "one\ntwo\nthree\nfour\n")?;
    assert!(!output.exists());

    let result = Command::new(env!("CARGO_BIN_EXE_headtail"))
        .arg(&input)
        .args(["-H", "2", "-T", "2"])
        .arg("-o")
        .arg(&output)
        .output()?;

    assert!(
        result.status.success(),
        "headtail failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(result.stdout.is_empty());
    assert_eq!(std::fs::read_to_string(&output)?, "one\ntwo\nthree\nfour\n");
    Ok(())
}

#[test]
fn outfile_reports_open_error() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("input.txt");
    let output = dir.path().join("missing-parent").join("output.txt");
    std::fs::write(&input, "one\ntwo\n")?;

    let result = Command::new(env!("CARGO_BIN_EXE_headtail"))
        .arg(&input)
        .arg("-o")
        .arg(&output)
        .output()?;

    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success());
    assert!(stderr.contains("IOError"), "unexpected stderr: {stderr}");
    assert!(!output.exists());
    Ok(())
}
