//! Object storage wrapper (`object_store`) for compacted board snapshots (`P09-01`, `D-014`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use inkroom_core::ids::{BoardId, VersionId};
use object_store::{
    ObjectStore, ObjectStoreExt, PutPayload, local::LocalFileSystem, memory::InMemory,
    path::Path as ObjectPath,
};

use crate::error::StoreError;

/// Canonical object-store key layout for board snapshots (`P09-01`):
/// `boards/{id}/snapshots/{ts}.bin`.
pub fn snapshot_key(board_id: BoardId, ts_nanos: i128) -> String {
    format!("boards/{board_id}/snapshots/{ts_nanos}.bin")
}

/// Canonical object-store key layout for board versions (`P14-01`):
/// `boards/{id}/versions/{version_id}.bin`.
pub fn version_key(board_id: BoardId, version_id: VersionId) -> String {
    format!("boards/{board_id}/versions/{version_id}.bin")
}

/// Thin wrapper over [`object_store::ObjectStore`] supporting local filesystem and in-memory backends.
#[derive(Clone, Debug)]
pub struct BlobStore {
    inner: Arc<dyn ObjectStore>,
    local_root: Option<PathBuf>,
}

impl BlobStore {
    /// Create a [`BlobStore`] backed by [`LocalFileSystem`] rooted at `dir`.
    ///
    /// Creates `dir` recursively if it does not yet exist.
    pub fn from_local_dir(dir: impl AsRef<Path>) -> Result<Self, StoreError> {
        let dir_path = dir.as_ref();
        std::fs::create_dir_all(dir_path).map_err(|err| StoreError::InvalidInput {
            field: "BLOB_STORE_URL",
            reason: format!("failed to initialize local blob directory: {err}"),
        })?;
        let canonical =
            std::fs::canonicalize(dir_path).map_err(|err| StoreError::InvalidInput {
                field: "BLOB_STORE_URL",
                reason: format!("failed to canonicalize local blob directory: {err}"),
            })?;
        let fs = LocalFileSystem::new_with_prefix(&canonical)?;
        Ok(Self {
            inner: Arc::new(fs),
            local_root: Some(canonical),
        })
    }

    /// Create an ephemeral in-memory [`BlobStore`] (primarily for unit/integration tests).
    pub fn in_memory() -> Self {
        Self {
            inner: Arc::new(InMemory::new()),
            local_root: None,
        }
    }

    /// Construct a [`BlobStore`] from a configured `BLOB_STORE_URL` (`file://...` or `memory://`).
    pub fn from_url(url: &str) -> Result<Self, StoreError> {
        if let Some(path) = url.strip_prefix("file://") {
            if path.is_empty() {
                return Err(StoreError::InvalidInput {
                    field: "BLOB_STORE_URL",
                    reason: "file:// blob store URL must include a directory path".to_owned(),
                });
            }
            return Self::from_local_dir(path);
        }
        if url == "memory://" {
            return Ok(Self::in_memory());
        }
        if url.starts_with("s3://") {
            return Err(StoreError::InvalidInput {
                field: "BLOB_STORE_URL",
                reason: "s3:// blob store backend is not enabled in this build; use file://"
                    .to_owned(),
            });
        }
        Err(StoreError::InvalidInput {
            field: "BLOB_STORE_URL",
            reason: "unsupported blob store URL scheme".to_owned(),
        })
    }

    /// Store a V2 snapshot blob under `boards/{board_id}/snapshots/{ts_nanos}.bin`
    /// and return its key string.
    pub async fn put_snapshot(
        &self,
        board_id: BoardId,
        ts_nanos: i128,
        data: Bytes,
    ) -> Result<String, StoreError> {
        let key = snapshot_key(board_id, ts_nanos);
        self.put_blob(&key, data).await?;
        Ok(key)
    }

    /// Store a V2 version checkpoint blob under `boards/{board_id}/versions/{version_id}.bin`
    /// and return its key string.
    pub async fn put_version(
        &self,
        board_id: BoardId,
        version_id: VersionId,
        data: Bytes,
    ) -> Result<String, StoreError> {
        let key = version_key(board_id, version_id);
        self.put_blob(&key, data).await?;
        Ok(key)
    }

    /// Store raw bytes at an explicit object-store key.
    pub async fn put_blob(&self, key: &str, data: Bytes) -> Result<(), StoreError> {
        let path = parse_object_path(key)?;
        self.inner.put(&path, PutPayload::from(data)).await?;
        Ok(())
    }

    /// Read raw snapshot bytes from `key`.
    pub async fn get_snapshot(&self, key: &str) -> Result<Bytes, StoreError> {
        let path = parse_object_path(key)?;
        match self.inner.get(&path).await {
            Ok(result) => Ok(result.bytes().await?),
            Err(object_store::Error::NotFound { .. }) => Err(StoreError::NotFound),
            Err(err) => Err(StoreError::Blob(err)),
        }
    }

    /// Delete a blob at `key`, ignoring `NotFound`.
    pub async fn delete_blob(&self, key: &str) -> Result<(), StoreError> {
        let path = parse_object_path(key)?;
        match self.inner.delete(&path).await {
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(err) => Err(StoreError::Blob(err)),
        }
    }

    /// Verify that the backing object store is reachable within `timeout` (`/readyz`).
    pub async fn check_health(&self, timeout: Duration) -> Result<(), StoreError> {
        if let Some(root) = &self.local_root {
            let root = root.clone();
            let is_dir = tokio::time::timeout(
                timeout,
                tokio::task::spawn_blocking(move || std::fs::metadata(&root).map(|m| m.is_dir())),
            )
            .await
            .map_err(|_| StoreError::Timeout)?
            .map_err(|err| StoreError::InvalidInput {
                field: "blob_store",
                reason: format!("blob health probe task failed: {err}"),
            })?
            .map_err(|err| StoreError::InvalidInput {
                field: "blob_store",
                reason: format!("blob directory unavailable: {err}"),
            })?;

            if !is_dir {
                return Err(StoreError::InvalidInput {
                    field: "blob_store",
                    reason: "blob root is not a directory".to_owned(),
                });
            }
        }

        tokio::time::timeout(timeout, self.inner.list_with_delimiter(None))
            .await
            .map_err(|_| StoreError::Timeout)??;

        Ok(())
    }
}

fn parse_object_path(key: &str) -> Result<ObjectPath, StoreError> {
    if key.is_empty() {
        return Err(StoreError::InvalidInput {
            field: "snapshot_key",
            reason: "blob key must not be empty".to_owned(),
        });
    }
    Ok(ObjectPath::parse(key)?)
}
