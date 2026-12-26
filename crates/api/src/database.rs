//! Read access to a database that another process owns.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use axum::http::StatusCode;
use tracing::warn;

use crate::Failure;

/// Opened when needed, because its owner may create or replace it at any time.
pub struct Database<T> {
    path: PathBuf,
    open: fn(&Path) -> index::Result<T>,
    /// With the number of the file. A damaged database is replaced by a new file,
    /// but an open connection would go on reading the old one.
    slot: Mutex<Option<(u64, T)>>,
}

impl<T: Send + 'static> Database<T> {
    pub fn new(path: PathBuf, open: fn(&Path) -> index::Result<T>) -> Arc<Self> {
        Arc::new(Self {
            path,
            open,
            slot: Mutex::new(None),
        })
    }

    fn run<R>(&self, query: impl Fn(&T) -> index::Result<R>) -> index::Result<R> {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        let file = std::fs::metadata(&self.path).map_or(0, |m| m.ino());
        if let Some((opened, database)) = slot.as_ref()
            && *opened == file
            && let Ok(value) = query(database)
        {
            return Ok(value);
        }
        *slot = None;
        let database = (self.open)(&self.path)?;
        let value = query(&database)?;
        *slot = Some((file, database));
        Ok(value)
    }

    pub async fn query<R: Send + 'static>(
        self: &Arc<Self>,
        query: impl Fn(&T) -> index::Result<R> + Send + 'static,
    ) -> Result<R, Failure> {
        let this = self.clone();
        match tokio::task::spawn_blocking(move || this.run(query)).await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(e)) => {
                let name = self.path.file_name().unwrap_or_default();
                warn!("cannot read {}: {e}", name.display());
                Err(Failure(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "index unavailable",
                ))
            }
            Err(_) => Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "internal error")),
        }
    }
}

#[cfg(test)]
mod tests {
    use events::Events;

    use super::*;

    #[test]
    fn a_replaced_database_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.db");
        let database = Database::new(path.clone(), Events::open_read_only);
        let next = || database.run(Events::next_id).ok();
        assert_eq!(next(), None);
        let mut events = Events::open(&path).unwrap();
        let event = events::Event {
            id: 7,
            camera: "gate".into(),
            object: config::Object::Car,
            start_ms: 1,
            last_ms: 2,
            end_ms: None,
            score: 0.5,
            best_ms: 1,
            area: events::Area::default(),
            zones: vec![],
            speed: None,
            description: None,
            recognised: events::Recognised::default(),
        };
        events.apply(&[events::Change::Event(event)]).unwrap();
        assert_eq!(next(), Some(8));
        for name in ["events.db", "events.db-wal", "events.db-shm"] {
            let _ = std::fs::rename(
                dir.path().join(name),
                dir.path().join(format!("old-{name}")),
            );
        }
        Events::open(&path).unwrap();
        assert_eq!(next(), Some(1));
    }
}
