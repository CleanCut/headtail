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
use same_file::Handle;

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

/// Returns the line ending of `line`, or `\n` for a final line without a terminator.
fn line_ending(line: &str) -> &'static str {
    if line.ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// Returns a handle identifying the file at `path`, or `None` if it cannot be opened.
fn file_id(path: &Path) -> Option<Handle> {
    Handle::from_path(path).ok()
}

/// Whether the file at `path` is still the file that was opened for reading.
///
/// FSEvents reports flags for a coalesced range of changes, so a Create event can
/// arrive for a file that already existed and was only modified. Comparing file
/// identities also catches a file that was replaced between events, even when the
/// watcher did not deliver a Remove event first.
fn is_open_file(path: &Path, opened_file: Option<&Handle>) -> bool {
    match (Handle::from_path(path), opened_file) {
        (Ok(current), Some(opened)) => &current == opened,
        _ => false,
    }
}

/// Read the next line from the file and pass it to the main thread, if there is one.
fn read_next_line(
    reader: &mut (dyn BufRead + Send),
    tx: &crossbeam_channel::Sender<Result<String, HeadTailError>>,
) {
    let mut line = String::new();
    match reader.read_line(&mut line) {
        Ok(0) => {}
        Ok(_) => {
            // If the main thread has closed the channel, it will soon cause us to exit
            // cleanly, so we can ignore the error.
            let _ = tx.send(Ok(line));
        }
        Err(e) => {
            trace!(target: "following file", "normal read error");
            let _ = tx.send(Err(e.into()));
        }
    }
}

/// React to a `Create` event for the followed file.
///
/// A `Create` event does not necessarily mean the file was recreated: FSEvents flags
/// accumulate, so a later modification can still carry the creation flag and the
/// watcher reports a `Create` for the file that is already open. Reopening and reading
/// the whole file in that case repeats everything already printed. Only reopen when the
/// file at the path is no longer the file that was opened.
fn handle_create(
    reader: &mut Box<dyn BufRead + Send>,
    opened_file: &mut Option<Handle>,
    tx: &crossbeam_channel::Sender<Result<String, HeadTailError>>,
    opts: &Opts,
) {
    let path = Path::new(
        opts.filename
            .as_deref()
            .expect("following requires a filename"),
    );
    if is_open_file(path, opened_file.as_ref()) {
        trace!(target: "following file", "create event for the open file; reading next line");
        read_next_line(&mut **reader, tx);
        return;
    }

    trace!(target: "following file", "detected possible file (re)creation");
    // The file has been recreated, so we need to re-open the input stream,
    // read *everything* that is in the new file, and resume tailing.
    match opts.input_stream() {
        Ok(new_reader) => {
            trace!(target: "following file", "succeeded reopening file");
            *reader = new_reader;
            *opened_file = file_id(path);
        }
        Err(e) => {
            if let ErrorKind::NotFound = e.kind() {
                trace!(target: "following file", "cannot find file...aborting reopen");
                return;
            }
            // The main thread reports errors sent over the channel.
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
                let _ = tx.send(Err(e.into()));
                break;
            }
        }
    }
}

pub fn headtail(opts: &Opts) -> Result<(), HeadTailError> {
    let mut reader = opts.input_stream()?;
    // Remember the file the reader was opened on so that a Create event can tell a
    // modification of that file apart from the file being replaced.
    let mut opened_file = opts.filename.as_deref().map(Path::new).and_then(file_id);
    let mut writer = opts.output_stream()?;

    // Do our head/tail thing
    let mut tail_buffer: VecDeque<String> = VecDeque::with_capacity(opts.tail + 1);
    let mut line_num = 0;
    let mut omitted = 0;
    // Line ending of the first input line, which the separator reuses.
    let mut newline = "";
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line)? {
            0 => {
                if opts.separator && omitted > 0 {
                    careful_write(
                        &mut writer,
                        &format!("[... {omitted} line(s) omitted ...]{newline}"),
                    )?;
                }
                for tail_line in &tail_buffer {
                    careful_write(&mut writer, tail_line)?;
                }
                let _ = writer.flush();
                break;
            }
            _ => {
                if newline.is_empty() {
                    newline = line_ending(&line);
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
                                read_next_line(&mut *reader, &tx);
                            }
                            EventKind::Create(_) => {
                                handle_create(&mut reader, &mut opened_file, &tx, &opts2);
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

#[cfg(all(test, any(unix, windows)))]
mod follow_tests {
    use super::*;
    use std::fs::{self, OpenOptions};
    use std::io::Write;

    fn follow_opts(path: &Path) -> Opts {
        Opts {
            filename: Some(path.to_string_lossy().into_owned()),
            head: 10,
            tail: 10,
            follow: true,
            sleep_interval: 0.025,
            outfile: None,
            separator: true,
        }
    }

    #[test]
    fn create_event_for_open_file_does_not_repeat_output() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("followed.txt");
        fs::write(&path, "first\nsecond\n").unwrap();
        let opts = follow_opts(&path);

        // Read the initial contents the way headtail() does, then keep the reader open.
        let mut reader = opts.input_stream().unwrap();
        let mut opened_file = file_id(&path);
        let mut initial = String::new();
        while reader.read_line(&mut initial).unwrap() > 0 {}
        assert_eq!(initial, "first\nsecond\n");
        let (tx, rx) = crossbeam_channel::bounded(8);

        // FSEvents can report a modification of this existing file as a Create event.
        // It must be handled as a modification, without repeating the initial output.
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"third\n").unwrap();
        file.flush().unwrap();
        handle_create(&mut reader, &mut opened_file, &tx, &opts);
        assert_eq!(rx.try_recv().unwrap().unwrap(), "third\n");
        assert!(rx.try_recv().is_err());
        drop(file);

        // Removing and recreating the file must still print the new file in full.
        fs::remove_file(&path).unwrap();
        fs::write(&path, "first\nsecond\nfourth\n").unwrap();
        handle_create(&mut reader, &mut opened_file, &tx, &opts);
        let mut recreated = String::new();
        while let Ok(line) = rx.try_recv() {
            recreated.push_str(&line.unwrap());
        }
        assert_eq!(recreated, "first\nsecond\nfourth\n");

        // The reopened file is now the open file, so its later modifications are read
        // from where the catch-up stopped rather than repeated.
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"fifth\n").unwrap();
        file.flush().unwrap();
        handle_create(&mut reader, &mut opened_file, &tx, &opts);
        let mut appended = String::new();
        while let Ok(line) = rx.try_recv() {
            appended.push_str(&line.unwrap());
        }
        assert_eq!(appended, "fifth\n");
    }
}
