use bytes::{Buf, BufMut, BytesMut};
use tokio_util::codec::{Decoder, Encoder};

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

// encoder

pub struct MessageFramer;

const MAX: usize = 1 << 16;

impl Decoder for MessageFramer {
    type Item = Message;
    type Error = std::io::Error;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        loop {
            if src.len() < 4 {
                // Not enough data to read length marker.
                return Ok(None);
            }
            // Read length marker.
            let mut length_bytes = [0u8; 4];
            length_bytes.copy_from_slice(&src[..4]);
            let length = u32::from_be_bytes(length_bytes) as usize;

            // Keepalives contain only a zero length prefix, with no tag or payload.
            if length == 0 {
                src.advance(4);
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
            // Consume exactly this frame, leaving any following frames buffered.
            src.advance(4 + length);

            return Ok(Some(Message { tag, payload }));
        }
    }
}

//Encoder
impl Encoder<Message> for MessageFramer {
    type Error = std::io::Error;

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

        // Reserve space in the buffer.
        dst.reserve(4 + item.payload.len() + 1);

        // Write the length and string to the buffer.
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
