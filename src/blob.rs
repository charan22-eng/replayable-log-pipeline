use std::{io::Write, path::PathBuf, sync::Arc};

use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use object_store::{ObjectStore, PutMode, aws::AmazonS3Builder, path::Path as ObjectPath};

use crate::model::sha256;

#[derive(Clone)]
pub enum Blobs {
    Local(PathBuf),
    S3(Arc<dyn ObjectStore>),
}

impl Blobs {
    pub async fn configured() -> Result<Self> {
        if let Ok(endpoint) = std::env::var("ULPF_S3_ENDPOINT") {
            let store = AmazonS3Builder::new()
                .with_endpoint(&endpoint)
                .with_allow_http(endpoint.starts_with("http://"))
                .with_region("us-east-1")
                .with_bucket_name(std::env::var("ULPF_S3_BUCKET")?)
                .with_access_key_id(std::env::var("ULPF_S3_ACCESS_KEY")?)
                .with_secret_access_key(std::env::var("ULPF_S3_SECRET_KEY")?)
                .build()?;
            return Ok(Self::S3(Arc::new(store)));
        }
        let root = PathBuf::from(crate::setting("ULPF_BLOB_DIR", ".local/blobs"));
        tokio::fs::create_dir_all(&root).await?;
        Ok(Self::Local(root))
    }

    pub async fn get(&self, key: &str) -> Result<Bytes> {
        let path = ObjectPath::parse(key)?;
        match self {
            Self::Local(root) => Ok(tokio::fs::read(root.join(path.as_ref())).await?.into()),
            Self::S3(store) => Ok(store.get(&path).await?.bytes().await?),
        }
    }

    pub async fn put(&self, key: &str, data: Bytes) -> Result<String> {
        let path = ObjectPath::parse(key)?;
        let expected = sha256(&data);
        match self {
            Self::Local(root) => {
                let name = root.join(path.as_ref());
                tokio::task::spawn_blocking(move || -> Result<()> {
                    let parent = name.parent().context("object has no parent directory")?;
                    std::fs::create_dir_all(parent)?;
                    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
                    temp.write_all(&data)?;
                    temp.as_file().sync_all()?;
                    match std::fs::hard_link(temp.path(), &name) {
                        Ok(()) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                        Err(error) => return Err(error.into()),
                    }
                    #[cfg(unix)]
                    {
                        // Sync newly created ancestor directory entries as well as the object entry.
                        for directory in parent
                            .ancestors()
                            .take_while(|dir| !dir.as_os_str().is_empty())
                        {
                            std::fs::File::open(directory)?.sync_all()?;
                        }
                    }
                    Ok(())
                })
                .await??;
            }
            Self::S3(store) => {
                match store
                    .put_opts(&path, data.into(), PutMode::Create.into())
                    .await
                {
                    Ok(_)
                    | Err(
                        object_store::Error::AlreadyExists { .. }
                        | object_store::Error::Precondition { .. },
                    ) => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
        let actual = self.get(key).await?;
        ensure!(
            sha256(&actual) == expected,
            "immutable object checksum mismatch for {key}"
        );
        Ok(expected)
    }
}
