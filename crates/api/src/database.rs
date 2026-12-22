//! Read access to a database that another process owns.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use axum::http::StatusCode;
use tracing::warn;

use crate::Failure;

/// Opened when needed, because its owner may create or replace it at any time.
pub struct Database<T> {
    path: PathBuf,
    open: fn(&Path) -> index::Result<T>,
    slot: Mutex<Option<T>>,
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
        if let Some(database) = slot.as_ref()
            && let Ok(value) = query(database)
        {
            return Ok(value);
        }
        *slot = None;
        let database = (self.open)(&self.path)?;
        let value = query(&database)?;
        *slot = Some(database);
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
