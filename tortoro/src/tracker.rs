use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4},
};

use anyhow::Context;
use reqwest::Url;
use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{self, SeqAccess, Visitor},
};

use crate::torrent::Torrent;

/// Parameters for an HTTP tracker announce request.
///
/// When building the URL, percent-encode `info_hash` and `peer_id` from their
/// raw bytes, rather than hex-encoding them. The derived Serde implementation
/// preserves the model's data; it does not build the tracker query string.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackerRequest {
    /// SHA-1 digest of the torrent's original bencoded `info` dictionary.
    pub info_hash: [u8; 20],

    /// This client's 20-byte identifier, kept stable for the download session.
    pub peer_id: String,

    /// TCP port on which this client listens for incoming peer connections.
    pub port: u16,

    /// Total bytes uploaded for this torrent during this session; initially 0.
    pub uploaded: u64,

    /// Total bytes downloaded for this torrent during this session; initially 0.
    pub downloaded: u64,

    /// Bytes still needed to complete the torrent, excluding verified data.
    /// For a fresh download, this is the total size of all files in the torrent.
    pub left: usize,

    /// Preferred peer-list format: 1 for compact binary peers, 0 for dictionaries.
    /// This is advisory; the tracker may return either format.
    pub compact: u8,
}

impl TrackerRequest {
    /// Encode the binary info hash directly, without UTF-8 conversion or
    /// passing its percent escapes through the form encoder a second time.
    pub fn to_query_string(&self) -> Result<String, serde_urlencoded::ser::Error> {
        let params = serde_urlencoded::to_string([
            ("peer_id", self.peer_id.clone()),
            ("port", self.port.to_string()),
            ("uploaded", self.uploaded.to_string()),
            ("downloaded", self.downloaded.to_string()),
            ("left", self.left.to_string()),
            ("compact", self.compact.to_string()),
        ])?;
        let info_hash: String = self
            .info_hash
            .iter()
            .map(|byte| format!("%{byte:02X}"))
            .collect();
        Ok(format!("info_hash={info_hash}&{params}"))
    }
}

/// A successful HTTP tracker announce response.
///
/// Decode the tracker response body with `serde_bencode::from_bytes`.
/// Responses containing `failure reason` require separate handling.
#[derive(Debug, Clone, Deserialize)]
pub struct TrackerResponse {
    /// Seconds to wait before sending the next regular announce request.
    pub interval: u64,

    /// Peers, supplied as compact bytes or a list of dictionaries.
    #[serde(default)]
    pub peers: Peers,
}

impl TrackerResponse {
    pub async fn get_peer_info_from_tracker(t: &Torrent) -> anyhow::Result<Self> {
        let info_hash = t.info_hash()?;
        let length = t.length();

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
        serde_bencode::from_bytes(&body).context("decode tracker response")
    }
}

#[derive(Debug, Clone, Default)]
pub struct Peers(pub Vec<SocketAddr>);

struct PeersVisitor;

impl<'de> Visitor<'de> for PeersVisitor {
    type Value = Peers;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("compact IPv4 peer bytes or a list of peer dictionaries")
    }

    fn visit_bytes<E>(self, v: &[u8]) -> std::prelude::v1::Result<Self::Value, E>
    where
        E: de::Error,
    {
        if v.len() % 6 != 0 {
            return Err(E::custom(format!(
                "Invalid peers string. Len is {}",
                v.len()
            )));
        }

        let chunks = v
            .chunks_exact(6)
            .map(|s| {
                SocketAddrV4::new(
                    Ipv4Addr::new(s[0], s[1], s[2], s[3]),
                    u16::from_be_bytes([s[4], s[5]]),
                )
                .into()
            })
            .collect();

        Ok(Peers(chunks))
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        #[derive(Deserialize)]
        struct Peer {
            ip: IpAddr,
            port: u16,
        }

        let mut peers = Vec::new();
        while let Some(peer) = seq.next_element::<Peer>()? {
            peers.push(SocketAddr::new(peer.ip, peer.port));
        }
        Ok(Peers(peers))
    }
}

impl<'de> Deserialize<'de> for Peers {
    fn deserialize<D>(deserializer: D) -> std::prelude::v1::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(PeersVisitor)
    }
}

impl Serialize for Peers {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        // Compact IPv4 bytes cannot represent IPv6; use dictionaries for mixed lists.
        if self.0.iter().any(SocketAddr::is_ipv6) {
            #[derive(Serialize)]
            struct Peer {
                ip: String,
                port: u16,
            }
            let peers: Vec<_> = self
                .0
                .iter()
                .map(|peer| Peer {
                    ip: peer.ip().to_string(),
                    port: peer.port(),
                })
                .collect();
            return peers.serialize(serializer);
        }
        let mut concat_slice = Vec::with_capacity(6 * self.0.len());
        for i in &self.0 {
            if let IpAddr::V4(ip) = i.ip() {
                concat_slice.extend(ip.octets());
            }
            concat_slice.extend(i.port().to_be_bytes());
        }
        serializer.serialize_bytes(&concat_slice)
    }
}

#[cfg(test)]
mod tests {
    use super::{TrackerRequest, TrackerResponse};

    #[test]
    fn decodes_ipv6_dictionary_and_roundtrips_mixed_peers() {
        let response: TrackerResponse = serde_bencode::from_bytes(
            b"d8:intervali60e5:peersld2:ip3:::14:porti6881eed2:ip9:127.0.0.14:porti6881eeee",
        )
        .unwrap();
        assert_eq!(response.peers.0[0].to_string(), "[::1]:6881");
        let encoded = serde_bencode::to_bytes(&response.peers).unwrap();
        let decoded: super::Peers = serde_bencode::from_bytes(&encoded).unwrap();
        assert_eq!(response.peers.0, decoded.0);
    }

    #[test]
    fn decodes_both_peer_formats() {
        let compact: TrackerResponse =
            serde_bencode::from_bytes(b"d8:intervali60e5:peers6:\x7f\x00\x00\x01\x1a\xe1e")
                .unwrap();
        let dictionaries: TrackerResponse =
            serde_bencode::from_bytes(b"d8:intervali60e5:peersld2:ip9:127.0.0.14:porti6881eeee")
                .unwrap();
        assert_eq!(compact.peers.0, dictionaries.peers.0);
        assert_eq!(compact.peers.0[0].to_string(), "127.0.0.1:6881");
    }

    #[test]
    fn query_encodes_binary_hash_without_double_encoding() {
        let request = TrackerRequest {
            info_hash: [
                0, 0xFF, 0x80, b' ', b'+', b'&', b'=', b'%', b'?', b'#', b'/', b'A', b'0', 1, 2, 3,
                4, 5, 6, 7,
            ],
            peer_id: "00112233445566778899".into(),
            port: 6881,
            uploaded: 0,
            downloaded: 0,
            left: 1234,
            compact: 1,
        };
        let query = request.to_query_string().unwrap();
        assert_eq!(
            query,
            "info_hash=%00%FF%80%20%2B%26%3D%25%3F%23%2F%41%30%01%02%03%04%05%06%07&peer_id=00112233445566778899&port=6881&uploaded=0&downloaded=0&left=1234&compact=1"
        );
        let mut url = reqwest::Url::parse("http://localhost/announce").unwrap();
        url.set_query(Some(&query));
        assert_eq!(url.query(), Some(query.as_str()));
    }
}
