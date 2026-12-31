use thiserror::Error;

#[derive(Error, Debug)]
pub enum HeadTailError {
    #[error("IO error: {0}")]
    IOError(#[from] std::io::Error),

    #[error("File watcher error: {0}")]
    FileWatcherError(#[from] notify::Error),

    #[error("Invalid sleep interval: {0} (must be a finite number of seconds that gives a duration of at least 1 nanosecond)")]
    InvalidSleepInterval(f64),
}
