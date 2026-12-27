pub mod errors;
pub mod opts;

use std::{
    collections::VecDeque,
    io::{BufRead, ErrorKind, Write},
    path::Path,
    time::Duration,
};

use errors::HeadTailError;
use log::trace;
use notify::{event::EventKind, Watcher};

use opts::Opts;

fn careful_write(writer: &mut dyn Write, line: &str) -> Result<(), HeadTailError> {
    if let Err(e) = writer.write(line.as_bytes()) {
        if e.kind() == ErrorKind::BrokenPipe {
            return Ok(());
        } else {
            return Err(e.into());
        }
    }
    Ok(())
}

/// Returns the line ending used by `line`, defaulting to `\n` for a final line
/// without a terminator.
fn line_ending(line: &str) -> &'static str {
    if line.ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// Builds the separator line shown between head and tail output.
///
/// A separator is only meaningful when both sections are displayed and at least
/// one line in between was omitted. With `-S`/`--separator`, the detailed
/// message including the number of omitted lines replaces the plain ellipsis.
fn omission_separator(
    head: usize,
    tail: usize,
    omitted: usize,
    detailed: bool,
    newline: &str,
) -> Option<String> {
    if head == 0 || tail == 0 || omitted == 0 {
        return None;
    }

    if detailed {
        Some(format!("[... {} line(s) omitted ...]{}", omitted, newline))
    } else {
        Some(format!("...{}", newline))
    }
}

pub fn headtail(opts: &Opts) -> Result<(), HeadTailError> {
    let mut reader = opts.input_stream()?;
    let mut writer = opts.output_stream()?;

    // Do our head/tail thing
    let mut tail_buffer: VecDeque<String> = VecDeque::with_capacity(opts.tail + 1);
    let mut line_num = 0;
    let mut omitted = 0;
    // Line ending used for the separator. This tracks the most recent
    // terminated input line so CRLF input keeps CRLF output even when the
    // final line has no terminator (for example with a tail of one line).
    let mut input_line_ending = "\n";
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line)? {
            0 => {
                if omitted > 0 && !tail_buffer.is_empty() {
                    if let Some(separator) = omission_separator(
                        opts.head,
                        opts.tail,
                        omitted,
                        opts.separator,
                        input_line_ending,
                    ) {
                        careful_write(&mut writer, &separator)?;
                    }
                }
                for tail_line in &tail_buffer {
                    careful_write(&mut writer, tail_line)?;
                }
                let _ = writer.flush();
                break;
            }
            _ => {
                if line.ends_with('\n') {
                    input_line_ending = line_ending(&line);
                }
                if opts.head > line_num {
                    line_num += 1;
                    trace!(target: "head line", "read line: {}", line.trim_end());
                    careful_write(&mut writer, &line)?;
                    let _ = writer.flush();
                } else {
                    tail_buffer.push_back(line);
                    if tail_buffer.len() > opts.tail {
                        tail_buffer.pop_front();
                        omitted += 1;
                    }
                }
            }
        }
    }

    // Keep following
    //
    // To avoid wasted CPU cycles, we can use a file system watcher (e.g.
    // `inotify(7)` on Linux).
    //
    // The `notify` crate provides several optimized file system watchers using
    // functionality built into operating systems. Should an optimized watcher
    // not be available, `notify` will default to a polling watcher.
    if opts.follow && opts.filename.is_some() {
        // Use a channel to send lines read back to the main thread
        // TODO: 1024 is an arbitrary number. Let's benchmark different values.
        let (tx, rx) = crossbeam_channel::bounded::<Result<String, HeadTailError>>(1024);

        // If using a polling watcher, respect the `--sleep-interval` argument.
        let sleep_interval = Duration::from_secs_f64(opts.sleep_interval);
        let config = notify::Config::default().with_poll_interval(sleep_interval);

        // Setup the file watcher
        let opts2 = opts.clone(); // TODO: Refactor so we don't need to clone opts
        let mut watcher = notify::RecommendedWatcher::new(
            move |res: notify::Result<notify::Event>| {
                match res {
                    Ok(event) => {
                        match event.kind {
                            EventKind::Any => trace!("EventKind::Any encountered"),
                            EventKind::Modify(m) => {
                                // TODO: Should(can?) we handle the truncation of a file? On macOS
                                // file truncation shows up as an EventKind::Modify(Metadata(Any)),
                                // which seems like could apply to events other than truncation.
                                trace!(target: "following file", "modified: {:?}", m);
                                let mut line = String::new();
                                match reader.read_line(&mut line) {
                                    Ok(0) => {}
                                    Ok(_) => {
                                        // If the main thread has closed the channel, it will soon cause
                                        // us to exit cleanly, so we can ignore the error.
                                        let _ = tx.send(Ok(line));
                                    }
                                    Err(e) => {
                                        // Can ignore channel send error for the same reason as above...
                                        trace!(target: "following file", "normal read error");
                                        let _ = tx.send(Err(e.into()));
                                    }
                                }
                            }
                            EventKind::Create(_) => {
                                trace!(target: "following file", "detected possible file (re)creation");
                                // The file has been recreated, so we need to re-open the input stream,
                                // read *everything* that is in the new file, and resume tailing.
                                let result = opts2.input_stream();
                                match result {
                                    Ok(new_reader) => {
                                        trace!(target: "following file", "succeeded reopening file");
                                        reader = new_reader;
                                    }
                                    Err(e) => {
                                        if let ErrorKind::NotFound = e.kind() {
                                            trace!(target: "following file", "cannot find file...aborting reopen");
                                            return;
                                        }
                                        // Can ignore channel send error for the same reason as above...
                                        let _ = tx.send(Err(e.into()));
                                    }
                                }
                                loop {
                                    let mut line = String::new();
                                    match reader.read_line(&mut line) {
                                        Ok(0) => {
                                            trace!(target: "following file", "catchup done");
                                            break;
                                        }
                                        Ok(_) => {
                                            trace!(target: "following file", "catchup read line: {}", line.trim_end());
                                            // If the main thread has closed the channel, it will soon cause us to
                                            // exit cleanly, so we can ignore the error.
                                            let _ = tx.send(Ok(line));
                                        }
                                        Err(e) => {
                                            // Can ignore sending error for same reason as 👆🏻
                                            let _ = tx.send(Err(e.into()));
                                            break;
                                        }
                                    }
                                }
                            }
                            EventKind::Remove(r) => {
                                trace!(target: "following file", "file removed: {:?}", r)
                            }
                            // We are being explicit about the variants we are ignoring just in case we
                            // need to research them.
                            EventKind::Access(_) => {}
                            EventKind::Other => {
                                trace!(target: "following file", "EventKind::Other encountered")
                            }
                        };
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e.into()));
                    }
                }
            },
            config,
        )?;

        // TODO: Figure out what to do about the possibility of a race condition between the initial
        // headtail and the following. See https://github.com/CleanCut/headtail/pull/17/files#r973220630
        watcher.watch(
            Path::new(opts.filename.as_ref().unwrap()),
            notify::RecursiveMode::NonRecursive,
        )?;

        // Loop over the lines sent from the `notify` watcher over a channel. This will block the
        // main thread without sleeping.
        for result in rx {
            let line = result?;
            careful_write(&mut writer, &line)?;
            let _ = writer.flush();
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{line_ending, omission_separator};

    #[test]
    fn ellipsis_separator_for_omitted_lines() {
        assert_eq!(
            omission_separator(10, 10, 5, false, "\n").as_deref(),
            Some("...\n")
        );
    }

    #[test]
    fn detailed_separator_includes_omitted_count() {
        assert_eq!(
            omission_separator(10, 10, 5, true, "\n").as_deref(),
            Some("[... 5 line(s) omitted ...]\n")
        );
    }

    #[test]
    fn no_separator_without_omitted_lines() {
        assert_eq!(omission_separator(10, 10, 0, false, "\n"), None);
        assert_eq!(omission_separator(10, 10, 0, true, "\n"), None);
    }

    #[test]
    fn no_separator_when_head_or_tail_is_disabled() {
        assert_eq!(omission_separator(0, 10, 5, false, "\n"), None);
        assert_eq!(omission_separator(10, 0, 5, false, "\n"), None);
        assert_eq!(omission_separator(0, 10, 5, true, "\n"), None);
        assert_eq!(omission_separator(10, 0, 5, true, "\n"), None);
    }

    #[test]
    fn separator_uses_requested_line_ending() {
        assert_eq!(
            omission_separator(2, 2, 1, false, "\r\n").as_deref(),
            Some("...\r\n")
        );
        assert_eq!(
            omission_separator(2, 2, 1, true, "\r\n").as_deref(),
            Some("[... 1 line(s) omitted ...]\r\n")
        );
    }

    #[test]
    fn line_ending_detects_crlf_and_defaults_to_lf() {
        assert_eq!(line_ending("one\r\n"), "\r\n");
        assert_eq!(line_ending("one\n"), "\n");
        assert_eq!(line_ending("one"), "\n");
        assert_eq!(line_ending(""), "\n");
    }
}
