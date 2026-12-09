//! One-request loopback server. Never contacts registries or uses the system proxy.
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub(super) struct MockHttp {
    pub url: String,
    request: Receiver<String>,
    release: Sender<()>,
    worker: Option<JoinHandle<()>>,
}

impl MockHttp {
    pub fn new(status: u16, body: &str, stall: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback server");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let url = format!(
            "http://{}/test",
            listener.local_addr().expect("local address")
        );
        let response = format!(
            "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (request_tx, request) = mpsc::channel();
        let (release, release_rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(5) {
                let Ok((mut stream, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                };
                stream
                    .set_nonblocking(false)
                    .expect("blocking request stream");
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .expect("read timeout");
                stream
                    .set_write_timeout(Some(Duration::from_secs(3)))
                    .expect("write timeout");
                let mut reader = BufReader::new(&mut stream);
                let mut headers = String::new();
                let mut content_length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).expect("read headers") == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some((key, value)) = line.split_once(':')
                        && key.eq_ignore_ascii_case("content-length")
                    {
                        content_length = value
                            .trim()
                            .parse::<usize>()
                            .expect("content length")
                            .min(65_536);
                    }
                    headers.push_str(&line);
                }
                let mut body = vec![0; content_length];
                reader.read_exact(&mut body).expect("request body");
                headers.push_str("\r\n");
                headers.push_str(&String::from_utf8_lossy(&body));
                let _ = request_tx.send(headers);
                if stall {
                    let _ = release_rx.recv_timeout(Duration::from_secs(5));
                }
                let _ = stream.write_all(response.as_bytes());
                return;
            }
        });
        Self {
            url,
            request,
            release,
            worker: Some(worker),
        }
    }

    pub fn request(&self) -> String {
        self.request
            .recv_timeout(Duration::from_secs(5))
            .expect("request reached loopback server")
    }
}

impl Drop for MockHttp {
    fn drop(&mut self) {
        let _ = self.release.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
