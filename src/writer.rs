//! A single background thread that performs every disk write, in order. One writer means two
//! saves of the same note can never race; a barrier lets quitting wait for the queue.

use std::{path::PathBuf, sync::mpsc, thread, time::Duration};

use crate::store::{NoteId, SaveJob, write_atomic};

enum Msg {
    Save(SaveJob),
    /// Any other file (settings.json); failures are only logged.
    Write(PathBuf, String),
    /// Remove a file (a trash copy being restored); a missing file is fine.
    Remove(PathBuf),
    Barrier(mpsc::Sender<()>),
}

/// The outcome of one [`SaveJob`].
#[derive(Debug)]
pub struct Saved {
    pub id: NoteId,
    pub revision: u64,
    pub result: Result<(), String>,
}

pub struct Writer {
    tx: mpsc::Sender<Msg>,
}

impl Writer {
    /// Start the writer thread; results arrive on the returned channel.
    pub fn spawn() -> (Writer, async_channel::Receiver<Saved>) {
        let (tx, rx) = mpsc::channel::<Msg>();
        let (done_tx, done_rx) = async_channel::unbounded();
        thread::Builder::new()
            .name("notepad2-writer".into())
            .spawn(move || {
                for msg in rx {
                    match msg {
                        Msg::Save(job) => {
                            let result = job.run().map_err(|e| e.to_string());
                            if let Err(e) = &result {
                                tracing::warn!("saving {}: {e}", job.path.display());
                            }
                            let _ = done_tx.send_blocking(Saved {
                                id: job.id,
                                revision: job.revision,
                                result,
                            });
                        }
                        Msg::Write(path, contents) => {
                            if let Err(e) = write_atomic(&path, contents.as_bytes()) {
                                tracing::warn!("writing {}: {e}", path.display());
                            }
                        }
                        Msg::Remove(path) => match std::fs::remove_file(&path) {
                            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                                tracing::warn!("removing {}: {e}", path.display());
                            }
                            _ => {}
                        },
                        Msg::Barrier(ack) => {
                            let _ = ack.send(());
                        }
                    }
                }
            })
            .expect("spawn writer thread");
        (Writer { tx }, done_rx)
    }

    pub fn save(&self, job: SaveJob) {
        let _ = self.tx.send(Msg::Save(job));
    }

    pub fn write(&self, path: PathBuf, contents: String) {
        let _ = self.tx.send(Msg::Write(path, contents));
    }

    pub fn remove(&self, path: PathBuf) {
        let _ = self.tx.send(Msg::Remove(path));
    }

    /// Block until every queued write has finished, or `timeout` passes. Returns whether
    /// the queue drained.
    pub fn flush(&self, timeout: Duration) -> bool {
        let (ack_tx, ack_rx) = mpsc::channel();
        if self.tx.send(Msg::Barrier(ack_tx)).is_err() {
            return false;
        }
        ack_rx.recv_timeout(timeout).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use jiff::Timestamp;

    #[test]
    fn writes_in_order_and_flushes() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        let id = store.create(Timestamp::now());
        let (writer, done) = Writer::spawn();
        for text in ["one", "two", "three"] {
            store.set_text(&id, text, Timestamp::now());
            writer.save(store.save_job(&id));
        }
        assert!(writer.flush(Duration::from_secs(5)));
        assert_eq!(std::fs::read_to_string(store.note_path(&id)).unwrap(), "three");
        let revisions: Vec<u64> = std::iter::from_fn(|| done.try_recv().ok()).map(|s| s.revision).collect();
        assert_eq!(revisions, vec![1, 2, 3]);
    }
}
