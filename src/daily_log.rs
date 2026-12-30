//! Both applications use the same plain-text format and rotate by event time.
use chrono::{DateTime, FixedOffset, NaiveDate};
use std::{
    fs::{File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
    thread::{self, JoinHandle},
};

type LogEntry = (DateTime<FixedOffset>, String);

pub struct LogWriter {
    queue: Option<SyncSender<LogEntry>>,
    worker: Option<JoinHandle<()>>,
    failed: Arc<AtomicBool>,
}

impl LogWriter {
    pub fn start(dir: PathBuf) -> Self {
        let (queue, entries) = sync_channel::<LogEntry>(4096);
        let failed = Arc::new(AtomicBool::new(false));
        let error = failed.clone();
        let worker = thread::spawn(move || {
            let mut current = None;
            for (time, line) in entries {
                if append(&mut current, &dir, time, &line).is_err() {
                    current = None;
                    error.store(true, Ordering::Relaxed);
                }
            }
        });
        Self {
            queue: Some(queue),
            worker: Some(worker),
            failed,
        }
    }

    pub fn try_write(&self, time: DateTime<FixedOffset>, text: String) -> bool {
        self.queue.as_ref().unwrap().try_send((time, text)).is_ok()
    }

    pub fn take_error(&self) -> bool {
        self.failed.swap(false, Ordering::Relaxed)
    }

    pub fn write_final(self, line: String) {
        let _ = self
            .queue
            .as_ref()
            .unwrap()
            .send((chrono::Local::now().fixed_offset(), line));
    }
}

impl Drop for LogWriter {
    fn drop(&mut self) {
        self.queue.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub fn write_log(dir: &Path, now: DateTime<FixedOffset>, msg: &str) -> std::io::Result<()> {
    append(&mut None, dir, now, msg)
}

fn append(
    current: &mut Option<(NaiveDate, File)>,
    dir: &Path,
    now: DateTime<FixedOffset>,
    msg: &str,
) -> std::io::Result<()> {
    let day = now.date_naive();
    let file = match current {
        Some((date, file)) if *date == day => file,
        _ => {
            std::fs::create_dir_all(dir)?;
            let path = dir.join(format!("{day}.log"));
            let file = OpenOptions::new().append(true).create(true).open(path)?;
            &mut current.insert((day, file)).1
        }
    };
    let sanitized;
    let line = if msg.contains(['\r', '\n']) {
        sanitized = msg.replace(['\r', '\n'], " ");
        &sanitized
    } else {
        msg
    };
    writeln!(file, "{}  {}", now.format("%Y-%m-%d %H:%M:%S %:z"), line)
}
