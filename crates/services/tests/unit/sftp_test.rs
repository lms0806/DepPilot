use super::*;
use std::{
    io::{Cursor, Result as IoResult},
    sync::{Arc, Mutex},
};

struct Capture(Arc<Mutex<Vec<u8>>>);
impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> IoResult<usize> {
        self.0.lock().expect("capture lock").extend(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> IoResult<()> {
        Ok(())
    }
}
type CapturedClient = (Sftp, Arc<Mutex<Vec<u8>>>);
pub(crate) fn client(replies: Vec<Vec<u8>>) -> CapturedClient {
    let output = Arc::new(Mutex::new(Vec::new()));
    let mut input = Vec::new();
    for reply in replies {
        input.extend(
            u32::try_from(reply.len())
                .expect("fixture packet length")
                .to_be_bytes(),
        );
        input.extend(reply);
    }
    (
        Sftp {
            child: None,
            input: Box::new(Capture(Arc::clone(&output))),
            output: Box::new(Cursor::new(input)),
            id: 0,
        },
        output,
    )
}
pub(crate) fn reply(kind: u8, id: u32, body: &[u8]) -> Vec<u8> {
    let mut bytes = vec![kind];
    bytes.extend(id.to_be_bytes());
    bytes.extend(body);
    bytes
}
pub(crate) fn status(id: u32, code: u32) -> Vec<u8> {
    let mut body = code.to_be_bytes().to_vec();
    string(b"fixture status", &mut body).expect("status message");
    string(b"", &mut body).expect("language");
    reply(101, id, &body)
}
pub(crate) fn handle(id: u32) -> Vec<u8> {
    let mut body = Vec::new();
    string(b"handle", &mut body).expect("handle");
    reply(102, id, &body)
}
pub(crate) fn data(id: u32, bytes: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    string(bytes, &mut body).expect("data");
    reply(103, id, &body)
}

pub(crate) fn written_chunks(bytes: Vec<u8>) -> Vec<Vec<u8>> {
    let mut frames = Packet {
        data: bytes,
        position: 0,
    };
    let mut chunks = Vec::new();
    while frames.position < frames.data.len() {
        let length = usize::try_from(frames.number().expect("frame length")).expect("usize length");
        let mut packet = Packet {
            data: frames.take(length).expect("frame").to_vec(),
            position: 0,
        };
        let kind = packet
            .take(1)
            .expect("kind")
            .first()
            .copied()
            .expect("kind byte");
        packet.number().expect("request ID");
        if kind == 6 {
            packet.bytes().expect("file handle");
            packet.take(8).expect("offset");
            chunks.push(packet.bytes().expect("write data"));
        }
    }
    chunks
}

#[test]
fn reads_binary_data_and_closes_on_eof() {
    let (mut client, requests) = client(vec![
        handle(1),
        data(2, b"\0\xff\r\n"),
        status(3, 1),
        status(4, 0),
    ]);
    assert_eq!(client.read("/app/bun.lockb", 100).unwrap(), b"\0\xff\r\n");
    let mut packets = Packet {
        data: requests.lock().unwrap().clone(),
        position: 0,
    };
    let mut types = Vec::new();
    while packets.position < packets.data.len() {
        let length = usize::try_from(packets.number().unwrap()).unwrap();
        types.push(*packets.take(length).unwrap().first().unwrap());
    }
    assert_eq!(types, vec![3, 5, 5, 4]);
}
#[test]
fn oversized_file_is_rejected_and_handle_closed() {
    let (mut client, requests) = client(vec![handle(1), data(2, b"too large"), status(3, 0)]);
    assert!(
        client
            .read("/app/package.json", 2)
            .unwrap_err()
            .contains("limit")
    );
    assert!(
        !requests.lock().unwrap().is_empty(),
        "Client must send requests before rejecting size"
    );
}
#[test]
fn writes_binary_data_and_propagates_permission_failure() {
    let (mut client, _) = client(vec![handle(1), status(2, 3), status(3, 0)]);
    assert!(
        client
            .write("/app/Cargo.lock", b"\xff")
            .unwrap_err()
            .contains("SFTP error 3")
    );
}
#[test]
fn rejects_response_id_mismatch_and_truncated_or_oversized_packets() {
    let (mut mismatch, _) = client(vec![handle(99)]);
    assert!(
        mismatch
            .read("/app/file", 100)
            .unwrap_err()
            .contains("ID mismatch")
    );
    let (mut truncated, _) = client(vec![reply(103, 1, &[0, 0, 0, 20, 1])]);
    let mut response = truncated.receive().unwrap();
    response.take(5).unwrap();
    assert!(
        response.bytes().is_err(),
        "Truncated length-prefixed data must fail"
    );
    let mut packet = Packet {
        data: vec![],
        position: usize::MAX,
    };
    assert!(
        packet.take(1).is_err(),
        "Packet cursor arithmetic must not panic"
    );
    let (mut oversized, _) = client(vec![]);
    oversized.output = Box::new(Cursor::new(1_048_577u32.to_be_bytes()));
    assert!(
        oversized.receive().is_err(),
        "Oversized server frames must fail before allocating"
    );
}
#[test]
fn directory_listing_preserves_unicode_and_distinguishes_symlinks() {
    let mut body = 3u32.to_be_bytes().to_vec();
    for (name, mode) in [
        ("한글 프로젝트", 0o040755u32),
        ("package.json", 0o100644),
        ("linked", 0o120777),
    ] {
        string(name.as_bytes(), &mut body).unwrap();
        string(b"", &mut body).unwrap();
        body.extend(4u32.to_be_bytes());
        body.extend(mode.to_be_bytes());
    }
    let (mut client, _) = client(vec![
        handle(1),
        reply(104, 2, &body),
        status(3, 1),
        status(4, 0),
    ]);
    let entries = client.list("/app").unwrap();
    assert_eq!(entries.first().unwrap().name, "한글 프로젝트");
    assert!(
        entries.first().unwrap().directory,
        "Directory mode must be recognized"
    );
    assert!(
        entries.get(1).unwrap().file,
        "Regular file mode must be recognized"
    );
    assert!(
        !entries.get(2).unwrap().directory && !entries.get(2).unwrap().file,
        "Symlinks must not be traversed"
    );
}
#[test]
fn malformed_directory_name_is_rejected_and_missing_remove_is_idempotent() {
    let mut body = 1u32.to_be_bytes().to_vec();
    string(b"../escape", &mut body).unwrap();
    string(b"", &mut body).unwrap();
    body.extend(4u32.to_be_bytes());
    body.extend(0o100644u32.to_be_bytes());
    let (mut listing, _) = client(vec![handle(1), reply(104, 2, &body), status(3, 0)]);
    assert!(
        listing.list("/app").is_err(),
        "Server names cannot escape their parent"
    );
    let (mut removal, _) = client(vec![status(1, 2)]);
    removal.remove("/app/missing.lock").unwrap();
}
