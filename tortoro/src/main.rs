use anyhow::Context;
use clap::{Parser, Subcommand};
use futures_util::StreamExt;
use reqwest::Url;
use std::{net::SocketAddr, path::PathBuf, str::FromStr};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tortoro::{
    peer::{Handshake, MessageFramer},
    torrent::{Keys, Torrent},
    tracker::{TrackerRequest, TrackerResponse},
};
#[derive(Debug, Subcommand)]
pub enum Command {
    Decode {
        value: String,
    },
    Info {
        torrent: PathBuf,
    },
    Peers {
        torrent: PathBuf,
    },
    HandShake {
        torrent: PathBuf,
        peer: String,
    },
    DownloadPiece {
        #[arg(short)]
        output: PathBuf,
        torrent: PathBuf,
        piece: usize,
    },
}
#[derive(Parser, Debug)]
#[command(author, version, about, long_about=None)]
pub struct Args {
    #[command(subcommand)]
    pub command: Command,
}
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    match args.command {
        Command::Decode { value } => {
            let v: serde_json::Value = serde_bencode::from_str(&value)?;
            println!("{:#?}", v);
        }
        Command::Info { torrent } => {
            let dot_torrent = std::fs::read(torrent.as_path())?;
            let t: Torrent = serde_bencode::from_bytes(&dot_torrent)?;
            let length = if let Keys::SingleFile { length } = t.info.keys {
                length
            } else {
                todo!();
            };
            println!("TrackerUrl: {}", &t.announce);

            let info_hash = t.info_hash()?;

            println!("Info Hash: {}", hex::encode(info_hash));
            println!("PieceLen: {}", &t.info.piece_length);
            for h in &t.info.pieces.0 {
                println!("{}", hex::encode(&h));
            }

            let tracker_req = TrackerRequest {
                info_hash: info_hash.into(),
                peer_id: String::from("00112233445566778899"),
                port: 6881,
                uploaded: 0,
                downloaded: 0,
                left: length,
                compact: 1,
            };
        }
        Command::Peers { torrent } => {
            let dot_torrent = std::fs::read(torrent.as_path())?;
            let t: Torrent = serde_bencode::from_bytes(&dot_torrent)?;
            let length = if let Keys::SingleFile { length } = t.info.keys {
                length
            } else {
                todo!();
            };
            println!("TrackerUrl: {}", &t.announce);

            let info_hash = t.info_hash()?;

            let tracker_req = TrackerRequest {
                info_hash: info_hash,
                peer_id: String::from("00112233445566778899"),
                port: 6881,
                uploaded: 0,
                downloaded: 0,
                left: length,
                compact: 1,
            };

            let mut tracker_url = Url::parse(&t.announce)?;
            let query_params = tracker_req
                .to_query_string()
                .context("encode tracker query")?;
            tracker_url.set_query(Some(&query_params));
            let res = reqwest::get(tracker_url).await?;
            let body = res.bytes().await?;
            let tracker_resp: TrackerResponse = serde_bencode::from_bytes(&body)?;

            for peer in tracker_resp.peers.0 {
                println!("{peer}");
            }
        }
        Command::HandShake { torrent, peer } => {
            let dot_torrent = std::fs::read(torrent.as_path())?;
            let t: Torrent = serde_bencode::from_bytes(&dot_torrent)?;
            let info_hash = t.info_hash()?;
            let peer_addr = SocketAddr::from_str(&peer)?;
            let mut peer = tokio::net::TcpStream::connect(peer_addr).await?;

            let handshake = Handshake::new(info_hash, *b"00112233445566778899");
            let request = handshake.into_bytes();
            peer.write_all(&request).await.context("send handshake")?;

            let mut response = [0u8; 68];
            peer.read_exact(&mut response)
                .await
                .context("read handshake")?;
            anyhow::ensure!(
                response[0] == 19 && &response[1..20] == b"BitTorrent protocol",
                "invalid peer handshake protocol"
            );
            anyhow::ensure!(
                response[28..48] == info_hash,
                "peer handshake info hash does not match torrent"
            );
            println!("Peer ID: {}", hex::encode(&response[48..68]));
        }
        Command::DownloadPiece {
            output,
            torrent,
            piece,
        } => {
            let dot_torrent = std::fs::read(torrent.as_path())?;
            let t: Torrent = serde_bencode::from_bytes(&dot_torrent)?;
            let info_hash = t.info_hash()?;

            let length = if let Keys::SingleFile { length } = t.info.keys {
                length
            } else {
                todo!();
            };

            let tracker_req = TrackerRequest {
                info_hash: info_hash,
                peer_id: String::from("00112233445566778899"),
                port: 6881,
                uploaded: 0,
                downloaded: 0,
                left: length,
                compact: 1,
            };

            let mut tracker_url = Url::parse(&t.announce)?;
            let query_params = tracker_req
                .to_query_string()
                .context("encode tracker query")?;
            tracker_url.set_query(Some(&query_params));
            let res = reqwest::get(tracker_url).await?;
            let body = res.bytes().await?;
            let tracker_resp: TrackerResponse = serde_bencode::from_bytes(&body)?;

            let peer_addr = &tracker_resp.peers.0[0];
            let mut peer = tokio::net::TcpStream::connect(peer_addr).await?;

            let handshake = Handshake::new(info_hash, *b"00112233445566778899");
            let request = handshake.into_bytes();
            peer.write_all(&request).await.context("send handshake")?;

            let mut response = [0u8; 68];
            peer.read_exact(&mut response)
                .await
                .context("read handshake")?;
            anyhow::ensure!(
                response[0] == 19 && &response[1..20] == b"BitTorrent protocol",
                "invalid peer handshake protocol"
            );
            anyhow::ensure!(
                response[28..48] == info_hash,
                "peer handshake info hash does not match torrent"
            );
            println!("Peer ID: {}", hex::encode(&response[48..68]));
            let mut peer = tokio_util::codec::Framed::new(peer, MessageFramer);
            let msg = peer.next().await.expect("Always sends messages")?;
            eprintln!("{:#?}", msg.tag);
        }
    };

    Ok(())
}
