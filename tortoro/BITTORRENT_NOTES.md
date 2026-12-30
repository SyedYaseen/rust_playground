# BitTorrent notes: pieces, blocks and the download flow

A **piece** is the unit you *verify*. A **block** is the unit you *request*.

## Terms

- **`piece length`** (`info.piece_length`): number of file bytes in each piece, chosen by the torrent's creator. Usually a power of two (256 KiB, 512 KiB, 1 MiB).
- **`pieces`**: one SHA-1 hash per piece, concatenated. Each hash is always 20 bytes, whatever the piece size (hence `Vec<[u8; 20]>`).
- **Block**: a slice of a piece. Peers are normally asked for at most 16 KiB (16,384 bytes, `1 << 14`) per request.
- **Tracker**: tells you *who* the peers are. It does not send file data.
- **Peer**: tells you which pieces it has, and sends the blocks.

## Running example

A 1,000,000-byte file with a piece length of 262,144 (256 KiB):

```
File: 1,000,000 bytes
├── piece 0: 262,144   hash[0] (20 bytes)
├── piece 1: 262,144   hash[1]
├── piece 2: 262,144   hash[2]
└── piece 3: 213,568   hash[3]   <- last piece, whatever is left
```

## 1. Decode the `.torrent` file

Bencoded (line breaks added for reading):

```
d
  8:announce 31:http://tracker.example/announce
  4:info d
    6:length i1000000e
    4:name 8:file.bin
    12:piece length i262144e
    6:pieces 80:<80 raw bytes>      <- 4 hashes × 20 bytes
  e
e
```

This gives the tracker URL, file length, piece length and hashes. You also compute `info_hash`, the SHA-1 of the **bencoded `info` dictionary**, which identifies the torrent from here on.

## 2. Announce to the tracker

```
GET /announce?info_hash=<20 bytes>&peer_id=<your 20 bytes>&port=6881
    &uploaded=0&downloaded=0&left=1000000&compact=1
```

The reply is bencoded too. In compact form, each peer is 6 bytes (4 for the IP, 2 for the port, big-endian):

```
d 8:intervali1800e 5:peers 12:<12 bytes> e

C0 A8 01 0A 1A E1   -> 192.168.1.10:6881
0A 00 00 05 1A E1   -> 10.0.0.5:6881
```

UDP trackers exchange the same information in a binary format instead.

## 3. Talk to a peer (TCP)

```
you  -> peer   handshake (info_hash, your peer_id)
peer -> you    handshake (same info_hash, its peer_id)
peer -> you    bitfield
you  -> peer   interested
peer -> you    unchoke
you  -> peer   request (index, begin, length)
peer -> you    piece   (index, begin, block bytes)
```

The **bitfield** says which pieces the peer has, one bit per piece, starting from the highest bit:

```
1 1 0 1 0 0 0 0
│ │ │ │ └─┴─┴─┴─ padding (there are only 4 pieces)
│ │ │ └─ piece 3: has it
│ │ └─── piece 2: missing
│ └───── piece 1: has it
└─────── piece 0: has it
```

So ask this peer for pieces 0, 1 and 3, and get piece 2 elsewhere. A peer may also send `have` later when it gets a new piece.

## 4. Download in blocks

A full piece is 262,144 / 16,384 = **16 blocks**:

```
request(0,      0, 16384)  -> piece(0,      0, <16384 bytes>)
request(0,  16384, 16384)  -> piece(0,  16384, <16384 bytes>)
...
request(0, 245760, 16384)  -> piece(0, 245760, <16384 bytes>)
```

The last piece is 213,568 bytes: 13 full blocks (212,992) plus 576 bytes. That is 14 requests, the last with length 576.

Once all blocks of a piece have arrived, check `SHA1(piece) == hashes[index]`. There are no per-block hashes. If it matches, write it at file offset `index × piece_length`. If not, download the piece again.

In practice, send several requests (often around 5) before waiting for replies. Match replies by `index` and `begin`.

## Putting it together

```
decode torrent -> info_hash -> tracker -> peer list
  for each peer: handshake -> bitfield -> interested -> unchoke
    pick a piece the peer has and you still need
      request its blocks -> assemble -> verify hash -> save
```

With several peers, each can work on a different piece, taking the next one from a shared queue. If a peer disconnects or sends bad data, put the piece back in the queue. Get one piece from one peer working before adding concurrency.

## Notes on the Rust code

These refer to the commented-out section of `src/main.rs`.

**Rounding up the block count:**

```rust
let n_blocks = (pc_sz + (BLOCK_SIZE - 1)) / BLOCK_SIZE;
```

Integer division rounds down, so `213,568 / 16,384` gives 13 and misses the final 576 bytes. Adding `BLOCK_SIZE - 1` first gives 14, while an exact multiple stays the same (16 for a full piece). `pc_sz.div_ceil(BLOCK_SIZE)` does the same and reads better.

**Last piece size:** `length % pc_len` gives 0 when the file length is an exact multiple of the piece length, although the last piece is then a full one. This handles both cases:

```rust
let pc_sz = pc_len.min(length - piece * pc_len);
```

## Encoder and decoder (`src/peer.rs`)

TCP delivers a stream of bytes, not messages. One read may hold half a message, or two and a half. `MessageFramer` marks where each message starts and ends.

```
send:    Message -> encode -> dst (write buffer) -> socket
receive: socket  -> src (read buffer) -> decode  -> Message
```

`Framed` owns both buffers and does the socket reads and writes. Your code only converts between `Message` and bytes.

### Frame layout

```
| length  | tag    | payload          |
| 4 bytes | 1 byte | length - 1 bytes |
```

`length` is big-endian and counts the tag plus payload, **not** its own 4 bytes. A whole frame is therefore `4 + length` bytes.

A request for piece 0, offset 16384, size 16384:

```
00 00 00 0D | 06  | 00 00 00 00 | 00 00 40 00 | 00 00 40 00
length = 13 | tag | index       | begin       | size
```

A **keepalive** is just `00 00 00 00`: length 0, no tag, no payload.

The handshake does not use this framing. `Peer::new` writes and reads its 68 bytes directly, before wrapping the socket in `Framed`.

### Encoder: `Message` -> bytes

`item` is the message to send. `dst` is the outgoing buffer: what you append to it is what gets sent. It may already hold earlier unsent frames, so append, never overwrite.

1. Reject the message if `payload.len() + 1 > MAX`.
2. `reserve` room for `4 + 1 + payload.len()` bytes (only avoids repeated allocation).
3. Append the length, `payload.len() + 1`, as 4 big-endian bytes.
4. Append the tag (`put_u8(item.tag as u8)`).
5. Append the payload.

`encode` returning does not mean the bytes are on the network. `send` calls `encode` and then flushes `dst` to the socket.

### Decoder: bytes -> `Message`

`src` holds the bytes received and not yet used. `decode` returns one of three things:

| Return | Meaning |
|---|---|
| `Ok(Some(message))` | one whole frame was taken out of `src` |
| `Ok(None)` | not enough bytes yet; `Framed` reads more and calls again |
| `Err(e)` | the data is invalid |

1. Fewer than 4 bytes: `Ok(None)`.
2. Read `length` from the first 4 bytes, without removing them.
3. `length == 0` (keepalive): drop those 4 bytes and try the next frame.
4. `length > MAX`: error, so a bad peer cannot make you allocate huge buffers.
5. Fewer than `4 + length` bytes: `reserve` the rest and return `Ok(None)`.
6. `src[4]` is the tag. An unknown value is an error.
7. The payload is `src[5..4 + length]`.
8. `src.advance(4 + length)` removes this frame and keeps whatever follows.

Nothing is consumed until the whole frame is there (keepalives aside). That way the next call can start again from the length.

### Worked example

A `have` message for piece 42 is `00 00 00 05 04 00 00 00 2A`, arriving in three reads:

| Read | `src` holds | Result |
|---|---|---|
| `00 00` | 2 bytes | `None`: no full length yet |
| `00 05 04 00` | 6 bytes | `None`: length is 5, so 9 bytes are needed |
| `00 00 2A` | 9 bytes | `Some(Have, [0, 0, 0, 42])`, `src` is now empty |

### Possible cleanups

- The `loop` in `decode` never repeats. Replacing `return self.decode(src)` with `continue` makes it useful and avoids recursion on repeated keepalives.
- `if src.len() > 5` is unnecessary: when `length == 1`, `src[5..5]` is already empty.
