use crate::{
    torrent::{Torrent, TorrentFile},
    tracker::TrackerResponse,
};
use std::net::SocketAddrV4;

pub async fn all(t: &Torrent) -> anyhow::Result<Downloaded> {
    let tracker_resp = TrackerResponse::get_peer_info_from_tracker(t).await?;
    println!("Tracjer resp:   {:#?}", tracker_resp);

    
    
    Ok(Downloaded {
        bytes: Vec::new(),
        files: Vec::new(),
    })
}

pub async fn download_piece(peers: &[SocketAddrV4], piece_sz: usize, piece_hash: [u8; 20]) {}

pub async fn download_block(peer: &SocketAddrV4, block_i: usize, block_sz: usize) {}

// Contains the raw blob
pub struct Downloaded {
    bytes: Vec<u8>,
    files: Vec<TorrentFile>,
}

impl<'d> IntoIterator for &'d Downloaded {
    type Item = DownloadedFile<'d>;
    type IntoIter = DownloadedIter<'d>;

    fn into_iter(self) -> Self::IntoIter {
        DownloadedIter::new(self)
    }
}

// Associated type thats necessary for the intoiIterator impl.
pub struct DownloadedIter<'d> {
    downloaded: &'d Downloaded,
    files: std::slice::Iter<'d, TorrentFile>,
    offset: usize,
}

impl<'d> DownloadedIter<'d> {
    fn new(d: &'d Downloaded) -> Self {
        DownloadedIter {
            downloaded: d,
            files: d.files.iter(),
            offset: 0,
        }
    }
}

impl<'d> Iterator for DownloadedIter<'d> {
    type Item = DownloadedFile<'d>;

    fn next(&mut self) -> Option<Self::Item> {
        let file = self.files.next()?;
        let file_len = usize::try_from(file.length).expect("File len is mandatory");
        let bytes = &self.downloaded.bytes[self.offset..][..file_len];
        self.offset += file_len;
        Some(DownloadedFile { bytes, file })
    }
}

// The actual file after its been iterated and matched with the byte range based on the metadata in  the
pub struct DownloadedFile<'d> {
    bytes: &'d [u8],
    file: &'d TorrentFile,
}

impl<'d> DownloadedFile<'d> {
    pub fn bytes(&self) -> &'d [u8] {
        self.bytes
    }

    pub fn path(&self) -> &'d [String] {
        &self.file.path
    }
}
