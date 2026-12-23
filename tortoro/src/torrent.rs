use anyhow::Context;
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha1::Digest;

use std::fmt;
use std::path::{Path, PathBuf};

use crate::download::{self, Downloaded};

#[derive(Debug, Clone, Deserialize)]
pub struct Torrent {
    pub announce: String,
    pub info: Info,
}

#[derive(Debug, Clone)]
pub struct Hashes(pub Vec<[u8; 20]>);

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Info {
    pub name: String,

    #[serde(rename = "piece length")]
    pub piece_length: u64,
    pub pieces: Hashes,

    #[serde(flatten)]
    pub keys: Keys,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Keys {
    SingleFile { length: usize },
    MultiFile { files: Vec<TorrentFile> },
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TorrentFile {
    pub length: u64,
    pub path: Vec<String>,
}

impl Torrent {
    pub fn read(torr_path: PathBuf) -> anyhow::Result<Self> {
        let dot_torrent = std::fs::read(torr_path.as_path())?;
        let t: Torrent = serde_bencode::from_bytes(&dot_torrent)?;
        Ok(t)
    }

    pub fn print_tree(&self) {
        match &self.info.keys {
            Keys::SingleFile { length } => println!("{}", &self.info.name),
            Keys::MultiFile { files } => {
                for f in files.iter() {
                    println!("{}", f.path.join(std::path::MAIN_SEPARATOR_STR));
                }
            }
        }
    }

    pub fn length(&self) -> usize {
        match &self.info.keys {
            Keys::SingleFile { length } => *length,
            Keys::MultiFile { files } => {
                let l: u64 = files.iter().map(|f| f.length).sum();
                l as usize
            }
        }
    }

    pub fn info_hash(&self) -> anyhow::Result<[u8; 20]> {
        let info_encoded = serde_bencode::to_bytes(&self.info).context("reencode info dict")?;
        let mut hasher = sha1::Sha1::new();
        hasher.update(&info_encoded);
        Ok(hasher.finalize().into())
    }

    pub async fn download_all(t: &Torrent) -> anyhow::Result<Downloaded> {
        download::all(&t).await
    }
}

struct HashesVisitor;

impl<'de> Visitor<'de> for HashesVisitor {
    type Value = Hashes;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a byte str of size 20")
    }

    fn visit_bytes<E>(self, v: &[u8]) -> std::prelude::v1::Result<Self::Value, E>
    where
        E: de::Error,
    {
        if v.len() % 20 != 0 {
            return Err(E::custom(format!(
                "Invalid peice string. Len is {}",
                v.len()
            )));
        }
        let chunks = v.as_chunks().0.to_vec();
        Ok(Hashes(chunks))
    }
}

impl<'de> Deserialize<'de> for Hashes {
    fn deserialize<D>(deserializer: D) -> std::prelude::v1::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_bytes(HashesVisitor)
    }
}

impl Serialize for Hashes {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let concat_slice = self.0.concat();
        serializer.serialize_bytes(&concat_slice)
    }
}
