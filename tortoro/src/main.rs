5use clap::{Parser, Subcommand};
use std::path::PathBuf;
use tortoro::torrent::Torrent;

#[derive(Parser, Debug)]
#[command(author, version, about, long_about=None)]
pub struct Args {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    DownloadPiece {
        #[arg(short)]
        output: PathBuf,
        torrent: PathBuf,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    match args.command {
        Command::DownloadPiece { output, torrent } => {
            let t: Torrent = Torrent::read(torrent)?;
            t.print_tree();
            Torrent::download_all(&t).await;

            // let peer_addr = &tracker_resp.peers.0[0];

            // Moved tcp connection to peer.rs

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
            // //moved to peer.rs download section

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
