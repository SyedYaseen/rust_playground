use bytes::{Buf, BufMut, BytesMut};
use futures_util::{SinkExt, StreamExt};
use std::net::SocketAddrV4;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
use tokio_util::codec::{Decoder, Encoder, Framed};

pub struct Peer {
    pub addr: SocketAddrV4,
    pub stream: Framed<TcpStream, MessageFramer>,
    pub bitfield: Bitfield,
}

pub struct Bitfield {
    pub payload: Vec<u8>,
}

impl Bitfield {
    fn has_piece(&self, pc_idx: usize) -> bool {
        let byte_idx = pc_idx / 8;
        let bit_idx = pc_idx % 8;
        let byte = self.payload[byte_idx];

        (byte & 1_u8.rotate_right((bit_idx + 1) as u32)) != 0
    }

    fn pieces(&self) -> impl Iterator<Item = usize> {
        self.payload.iter().enumerate().flat_map(|(byte_i, byte)| {
            let mut mask = 1_u8.rotate_right(1);
            (0..u8::BITS).filter_map(move |bit_i| {
                let piece_i = byte_i * u8::BITS as usize + bit_i as usize;
                mask = mask >> 1;
                if byte & mask != 0 {
                    Some(piece_i)
                } else {
                    None
                }
            })
        })
    }

    fn from_payload(payload: Vec<u8>) -> Bitfield {
        Self { payload }
    }
}

const BLOCK_SIZE: usize = 1 << 14;

impl Peer {
    pub async fn new(peer_addr: SocketAddrV4, info_hash: [u8; 20]) -> anyhow::Result<Peer> {
        let mut peer_stream = tokio::net::TcpStream::connect(peer_addr).await?;

        let handshake = Handshake::new(info_hash, *b"00112233445566778899");
        let request = handshake.into_bytes();
        peer_stream.write_all(&request).await?;
        // .context("send handshake")?;

        let mut response = [0u8; 68];
        peer_stream.read_exact(&mut response).await?;
        // .context("read handshake")?;
        anyhow::ensure!(
            response[0] == 19 && &response[1..20] == b"BitTorrent protocol",
            "invalid peer handshake protocol"
        );
        anyhow::ensure!(
            response[28..48] == info_hash,
            "peer handshake info hash does not match torrent"
        );

        println!("Peer ID: {}", hex::encode(&response[48..68]));
        let mut peer = tokio_util::codec::Framed::new(peer_stream, MessageFramer);
        let bitfield = peer.next().await.expect("Always sends messages")?;
        assert_eq!(bitfield.tag, MessageTag::Bitfield);
        Ok(Peer {
            addr: peer_addr,
            stream: peer,
            bitfield: Bitfield::from_payload(bitfield.payload),
        })
    }

    pub async fn download(
        &mut self,
        piece_i: usize,
        block_i: usize,
        block_sz: usize,
    ) -> anyhow::Result<Vec<u8>> {
        anyhow::ensure!(self.bitfield.has_piece(piece_i));
        let req = BlockReq::new(
            piece_i as u32,
            (block_i * BLOCK_SIZE) as u32,
            block_sz as u32,
        );

        self.stream
            .send(Message {
                tag: MessageTag::Request,
                payload: [
                    req.index().to_be_bytes(), //index
                    req.begin().to_be_bytes(),
                    req.size().to_be_bytes(),
                ]
                .concat(),
            })
            .await?;

        let piece = self
            .stream
            .next()
            .await
            .ok_or_else(|| anyhow::anyhow!("peer disconnected before sending a piece"))??;

        anyhow::ensure!(piece.tag == MessageTag::Piece);

        let piece_payload = BlockPayload {
            index: piece.payload[0..4].try_into()?,
            begin: piece.payload[4..8].try_into()?,
            block: piece.payload[8..].to_vec(),
        };

        Ok(piece_payload.block)
    }
}

/// Fields of the 68-byte BitTorrent peer handshake, in wire order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handshake {
    /// Length of the protocol name: 19.
    pub pstrlen: u8,
    /// Protocol name: `BitTorrent protocol`.
    pub pstr: [u8; 19],
    /// Extension flags; all zeros when no extensions are supported.
    pub reserved: [u8; 8],
    /// SHA-1 hash identifying the torrent.
    pub info_hash: [u8; 20],
    /// Identifier of the peer sending this handshake.
    pub peer: [u8; 20],
}

impl Handshake {
    pub fn new(info_hash: [u8; 20], peer: [u8; 20]) -> Self {
        Handshake {
            pstrlen: 19,
            pstr: *b"BitTorrent protocol",
            reserved: [0; 8],
            info_hash,
            peer,
        }
    }

    pub fn into_bytes(&self) -> [u8; 68] {
        let mut request = [0u8; 68];
        request[0] = self.pstrlen;
        request[1..20].copy_from_slice(&self.pstr);
        request[20..28].copy_from_slice(&self.reserved);
        request[28..48].copy_from_slice(&self.info_hash);
        request[48..68].copy_from_slice(&self.peer);
        request
    }

    // pub fn from_bytes(&mut self) {
    //     let mut request = [0u8; 68];
    //     request[0] = self.pstrlen;
    //     request[1..20].copy_from_slice(&self.pstr);
    //     request[20..28].copy_from_slice(&self.reserved);
    //     request[28..48].copy_from_slice(&self.info_hash);
    //     request[48..68].copy_from_slice(&self.peer);
    // }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MessageTag {
    Choke = 0,
    Unchoke = 1,
    Interested = 2,
    NotInterested = 3,
    Have = 4,
    Bitfield = 5,
    Request = 6,
    Piece = 7,
    Cancel = 8,
}

#[derive(Debug, Clone)]
pub struct Message {
    pub tag: MessageTag,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct BlockPayload {
    pub index: [u8; 4],
    pub begin: [u8; 4],
    pub block: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct BlockReq {
    index: [u8; 4],
    begin: [u8; 4],
    size: [u8; 4],
}

impl BlockReq {
    pub fn new(index: u32, begin: u32, size: u32) -> Self {
        BlockReq {
            index: index.to_be_bytes(),
            begin: begin.to_be_bytes(),
            size: size.to_be_bytes(),
        }
    }

    pub fn index(&self) -> u32 {
        u32::from_be_bytes(self.index)
    }

    pub fn begin(&self) -> u32 {
        u32::from_be_bytes(self.begin)
    }

    pub fn size(&self) -> u32 {
        u32::from_be_bytes(self.size)
    }
}

// Message framing
//
// TCP delivers a stream of bytes, not messages, so every message is framed:
//
//   | length (4 bytes, big-endian) | tag (1 byte) | payload (length - 1 bytes) |
//
// `length` counts the tag and payload, but not its own 4 bytes.
// A length of 0 is a keepalive: no tag, no payload.
// `Framed` owns the buffers and the socket; `MessageFramer` only converts
// between bytes and `Message`.

pub struct MessageFramer;

/// Largest `length` accepted or sent (64 KiB).
const MAX: usize = 1 << 16;

// Decoder: bytes -> Message (runs on `stream.next()`).

impl Decoder for MessageFramer {
    type Item = Message;
    type Error = std::io::Error;

    /// `src` holds the bytes received and not yet used.
    ///
    /// - `Ok(Some(msg))`: one whole frame was removed from `src`
    /// - `Ok(None)`: incomplete; `Framed` reads more and calls again
    /// - `Err(_)`: invalid data
    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        loop {
            if src.len() < 4 {
                // Not enough data to read length marker.
                return Ok(None);
            }
            // Read the length without consuming it: if the frame is incomplete,
            // the next call has to start from the length again.
            let mut length_bytes = [0u8; 4];
            length_bytes.copy_from_slice(&src[..4]);
            let length = u32::from_be_bytes(length_bytes) as usize;

            // Keepalives contain only a zero length prefix, with no tag or payload.
            if length == 0 {
                src.advance(4); // drop it and try the next frame
                return self.decode(src);
            }

            // Check that the length is not too large to avoid a denial of
            // service attack where the server runs out of memory.
            if length > MAX {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("Frame of length {} is too large.", length),
                ));
            }

            if src.len() < 4 + length {
                // The full string has not yet arrived.
                //
                // We reserve more space in the buffer. This is not strictly
                // necessary, but is a good idea performance-wise.
                src.reserve(4 + length - src.len());

                // We inform the Framed that we need more bytes to form the next
                // frame.
                return Ok(None);
            }

            // The four-byte prefix counts the tag and payload, but not itself.
            let tag = match src[4] {
                // byte 4 follows the length at bytes 0..4
                0 => MessageTag::Choke,
                1 => MessageTag::Unchoke,
                2 => MessageTag::Interested,
                3 => MessageTag::NotInterested,
                4 => MessageTag::Have,
                5 => MessageTag::Bitfield,
                6 => MessageTag::Request,
                7 => MessageTag::Piece,
                8 => MessageTag::Cancel,
                unknown_tag => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("Unknown msg tag: {}", unknown_tag),
                    ));
                }
            };

            // Index 4 is the tag; payload starts at 5 and ends before 4 + length.
            let payload = if src.len() > 5 {
                src[5..4 + length].to_vec()
            } else {
                Vec::new()
            };
            // `advance` discards bytes from the front of `src`.
            // Consume exactly this frame, leaving any following frames buffered.
            src.advance(4 + length);

            return Ok(Some(Message { tag, payload }));
        }
    }
}

// Encoder: Message -> bytes (runs on `stream.send(msg)`).
impl Encoder<Message> for MessageFramer {
    type Error = std::io::Error;

    /// `dst` is the outgoing buffer: what is appended here gets sent when
    /// `Framed` flushes it (`send` does that). It may already hold unsent
    /// frames, so only append.
    fn encode(&mut self, item: Message, dst: &mut BytesMut) -> Result<(), Self::Error> {
        // Don't send a string if it is longer than the other end will
        // accept.
        if item.payload.len() + 1 > MAX {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Frame of length {} is too large.", item.payload.len() + 1),
            ));
        }

        // Convert the length into a byte array.
        // The cast to u32 cannot overflow due to the length check above.
        let len_slice = u32::to_be_bytes((item.payload.len() + 1) as u32);

        // Reserve space for length + tag + payload (avoids reallocating).
        dst.reserve(4 + item.payload.len() + 1);

        // Append in wire order: length, tag, payload.
        dst.extend_from_slice(&len_slice);
        dst.put_u8(item.tag as u8);
        dst.extend_from_slice(&item.payload[..]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_empty_payload() {
        let mut src = BytesMut::from(&[0, 0, 0, 1, 0][..]);
        let message = MessageFramer.decode(&mut src).unwrap().unwrap();
        assert!(matches!(message.tag, MessageTag::Choke));
        assert!(message.payload.is_empty());
        assert!(src.is_empty());
    }

    #[test]
    fn preserves_last_payload_byte_and_next_frame() {
        let mut src = BytesMut::from(&[0, 0, 0, 5, 4, 0, 0, 0, 42, 0, 0, 0, 1, 1][..]);
        let message = MessageFramer.decode(&mut src).unwrap().unwrap();
        assert!(matches!(message.tag, MessageTag::Have));
        assert_eq!(message.payload, [0, 0, 0, 42]);
        let next = MessageFramer.decode(&mut src).unwrap().unwrap();
        assert!(matches!(next.tag, MessageTag::Unchoke));
        assert!(src.is_empty());
    }

    #[test]
    fn waits_for_complete_frame_without_consuming_bytes() {
        let frame = [0, 0, 0, 5, 4, 0, 0, 0, 42];
        for end in 0..frame.len() {
            let mut src = BytesMut::from(&frame[..end]);
            assert!(MessageFramer.decode(&mut src).unwrap().is_none());
            assert_eq!(&src[..], &frame[..end]);
            src.extend_from_slice(&frame[end..]);
            assert_eq!(
                MessageFramer.decode(&mut src).unwrap().unwrap().payload,
                [0, 0, 0, 42]
            );
        }
    }

    #[test]
    fn skips_keepalives_before_next_message() {
        let mut src = BytesMut::from(&[0, 0, 0, 0][..]);
        assert!(MessageFramer.decode(&mut src).unwrap().is_none());
        assert!(src.is_empty());
        src.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1, 2]);
        let message = MessageFramer.decode(&mut src).unwrap().unwrap();
        assert!(matches!(message.tag, MessageTag::Interested));
        assert!(src.is_empty());
    }
}
