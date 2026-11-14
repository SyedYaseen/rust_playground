use anyhow::Context;
use clap::{Parser, Subcommand};
use futures_util::{SinkExt, StreamExt};
use reqwest::Url;
use sha1::{Digest, Sha1};
use std::path::PathBuf;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tortoro::{
    peer::{
        BlockPayload, BlockReq, Handshake, Message, MessageFramer,
        MessageTag::{self},
    },
    torrent::{Keys, Torrent},
    tracker::{TrackerRequest, TrackerResponse},
};
#[derive(Debug, Subcommand)]
pub enum Command {
    DownloadPiece {
        #[arg(short)]
        output: PathBuf,
        torrent: PathBuf,
    },
}
#[derive(Parser, Debug)]
#[command(author, version, about, long_about=None)]
pub struct Args {
    #[command(subcommand)]
    pub command: Command,
}

const BLOCK_SIZE: usize = 1 << 14;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    match args.command {
        Command::DownloadPiece { output, torrent } => {
            let t: Torrent = Torrent::read(torrent)?;
            let info_hash = t.info_hash()?;

            t.print_tree();

            let length = match t.info.keys {
                Keys::SingleFile { length } => length,
                Keys::MultiFile { files } => {
                    let mut l = 0;
                    for f in files {
                        l += f.length;
                    }
                    l as usize
                }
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
            let tracker_resp: TrackerResponse =
                serde_bencode::from_bytes(&body).context("decode tracker response")?;

            // let peer_addr = &tracker_resp.peers.0[0];
            // let mut peer = tokio::net::TcpStream::connect(peer_addr).await?;

            // let handshake = Handshake::new(info_hash, *b"00112233445566778899");
            // let request = handshake.into_bytes();
            // peer.write_all(&request).await.context("send handshake")?;

            // let mut response = [0u8; 68];
            // peer.read_exact(&mut response)
            //     .await
            //     .context("read handshake")?;
            // anyhow::ensure!(
            //     response[0] == 19 && &response[1..20] == b"BitTorrent protocol",
            //     "invalid peer handshake protocol"
            // );
            // anyhow::ensure!(
            //     response[28..48] == info_hash,
            //     "peer handshake info hash does not match torrent"
            // );
            // println!("Peer ID: {}", hex::encode(&response[48..68]));
            // let mut peer = tokio_util::codec::Framed::new(peer, MessageFramer);
            // let bitfield = peer.next().await.expect("Always sends messages")?;
            // assert_eq!(bitfield.tag, MessageTag::Bitfield);

            // peer.send(Message {
            //     tag: tortoro::peer::MessageTag::Interested,
            //     payload: Vec::new(),
            // })
            // .await?;

            // let unchoke = peer.next().await.expect("Always sends messages")?;
            // assert_eq!(unchoke.tag, MessageTag::Unchoke);

            // let pc_hash = t.info.pieces.0[piece];
            // let pc_len = t.info.piece_length as usize;
            // let pc_sz = if piece == t.info.pieces.0.len() - 1 {
            //     let last_pc_sz = length % pc_len;
            //     last_pc_sz
            // } else {
            //     pc_len
            // };
            // // BLOCK_SIZE - 1 is for rounding up, unclear on this still
            // let n_blocks = (pc_sz + (BLOCK_SIZE - 1)) / BLOCK_SIZE;

            // let mut all_blocks: Vec<u8> = Vec::with_capacity(pc_len);

            // Download not working

            // for block in 0..n_blocks {
            //     let block_len = (pc_sz - block * BLOCK_SIZE).min(BLOCK_SIZE);
            //     let req =
            //         BlockReq::new(piece as u32, (block * BLOCK_SIZE) as u32, block_len as u32);
            //     peer.send(Message {
            //         tag: MessageTag::Request,
            //         payload: [
            //             req.index().to_be_bytes(), //index
            //             req.begin().to_be_bytes(),
            //             req.size().to_be_bytes(),
            //         ]
            //         .concat(),
            //     })
            //     .await?;

            //     let piece = peer
            //         .next()
            //         .await
            //         .ok_or_else(|| anyhow::anyhow!("peer disconnected before sending a piece"))??;

            //     assert_eq!(piece.tag, MessageTag::Piece);
            //     let piece_payload = BlockPayload {
            //         index: piece.payload[0..4].try_into()?,
            //         begin: piece.payload[4..8].try_into()?,
            //         block: piece.payload[8..].to_vec(),
            //     };

            //     all_blocks.extend(piece_payload.block);
            // }

            // let mut hasher = Sha1::new();
            // hasher.update(all_blocks);
            // let hash: [u8; 20] = hasher.finalize().into();

            // assert_eq!(hash, pc_hash);
        }
    };

    Ok(())
}
