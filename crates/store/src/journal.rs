use std::sync::{Arc, Mutex};

use crate::error::StoreError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredEvent {
    pub seq: u64,
    pub kind: String,
    pub body: String,
    pub prev_hash: [u8; 32],
    pub hash: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotRow {
    pub seq: u64,
    pub chain_hash: [u8; 32],
    pub image: String,
    pub image_sha256: [u8; 32],
}

pub trait LedgerStore {
    fn append(&mut self, row: &StoredEvent) -> Result<(), StoreError>;

    fn load_events(&self) -> Result<Vec<StoredEvent>, StoreError>;

    fn put_snapshot(&mut self, snapshot: &SnapshotRow) -> Result<(), StoreError>;

    fn latest_snapshot(&self) -> Result<Option<SnapshotRow>, StoreError>;
}

impl<S: LedgerStore + ?Sized> LedgerStore for Box<S> {
    fn append(&mut self, row: &StoredEvent) -> Result<(), StoreError> {
        (**self).append(row)
    }
    fn load_events(&self) -> Result<Vec<StoredEvent>, StoreError> {
        (**self).load_events()
    }
    fn put_snapshot(&mut self, snapshot: &SnapshotRow) -> Result<(), StoreError> {
        (**self).put_snapshot(snapshot)
    }
    fn latest_snapshot(&self) -> Result<Option<SnapshotRow>, StoreError> {
        (**self).latest_snapshot()
    }
}

#[derive(Debug, Default)]
struct MemoryInner {
    events: Vec<StoredEvent>,
    snapshots: Vec<SnapshotRow>,
}

#[derive(Debug, Clone, Default)]
pub struct MemoryStore {
    inner: Arc<Mutex<MemoryInner>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, MemoryInner>, StoreError> {
        self.inner
            .lock()
            .map_err(|_| StoreError::Backend("memory store lock poisoned".to_string()))
    }

    pub fn tamper_row(&self, seq: u64, body: &str) -> Result<(), StoreError> {
        let mut inner = self.lock()?;
        let row = inner
            .events
            .iter_mut()
            .find(|row| row.seq == seq)
            .ok_or_else(|| StoreError::Validation(format!("no row {seq}")))?;
        row.body = body.to_string();
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.lock().map(|inner| inner.events.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl LedgerStore for MemoryStore {
    fn append(&mut self, row: &StoredEvent) -> Result<(), StoreError> {
        let mut inner = self.lock()?;
        let expected = inner.events.last().map(|r| r.seq).unwrap_or(0) + 1;
        if row.seq != expected {
            return Err(StoreError::Backend(format!(
                "append out of order: got seq {}, expected {expected}",
                row.seq
            )));
        }
        inner.events.push(row.clone());
        Ok(())
    }

    fn load_events(&self) -> Result<Vec<StoredEvent>, StoreError> {
        Ok(self.lock()?.events.clone())
    }

    fn put_snapshot(&mut self, snapshot: &SnapshotRow) -> Result<(), StoreError> {
        let mut inner = self.lock()?;
        inner.snapshots.retain(|s| s.seq != snapshot.seq);
        inner.snapshots.push(snapshot.clone());
        inner.snapshots.sort_by_key(|s| s.seq);
        Ok(())
    }

    fn latest_snapshot(&self) -> Result<Option<SnapshotRow>, StoreError> {
        Ok(self.lock()?.snapshots.last().cloned())
    }
}
