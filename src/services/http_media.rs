use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// AjooBlast-style lightweight HTTP local audio streamer (serves MP3/WAV/FLAC/OGG/WMA over LAN).
pub struct MediaServerHandle {
    pub running: Arc<AtomicBool>,
    pub port: u16,
}

pub fn start_audio_server(folder: PathBuf, port: u16) -> Result<MediaServerHandle, String> {
    let listener = TcpListener::bind(("0.0.0.0", port)).map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let running = Arc::new(AtomicBool::new(true));
    let flag = running.clone();

    std::thread::spawn(move || {
        while flag.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let f = folder.clone();
                    std::thread::spawn(move || {
                        let mut buf = [0u8; 2048];
                        if let Ok(n) = stream.read(&mut buf) {
                            let req = String::from_utf8_lossy(&buf[..n]);
                            let first = req.lines().next().unwrap_or("");
                            let path_part = first.split_whitespace().nth(1).unwrap_or("/");
                            if path_part == "/" {
                                let mut html = String::from("<html><body style='background:#0f1420;color:#ecf2ff;font-family:sans-serif'><h2>OmniShell Audio Stream</h2><ul>");
                                if let Ok(rd) = std::fs::read_dir(&f) {
                                    for e in rd.filter_map(|x| x.ok()) {
                                        let name = e.file_name().to_string_lossy().to_string();
                                        let low = name.to_lowercase();
                                        if low.ends_with(".mp3") || low.ends_with(".wav") || low.ends_with(".ogg") || low.ends_with(".flac") || low.ends_with(".wma") {
                                            html.push_str(&format!("<li><a style='color:#22d3ee' href='/file/{name}'>{name}</a></li>"));
                                        }
                                    }
                                }
                                html.push_str("</ul></body></html>");
                                let resp = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                    html.len(),
                                    html
                                );
                                let _ = stream.write_all(resp.as_bytes());
                            } else if let Some(fname) = path_part.strip_prefix("/file/") {
                                let clean = fname.replace("..", "").replace('/', "");
                                let target = f.join(clean);
                                if let Ok(bytes) = std::fs::read(&target) {
                                    let resp = format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                        bytes.len()
                                    );
                                    let _ = stream.write_all(resp.as_bytes());
                                    let _ = stream.write_all(&bytes);
                                } else {
                                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                                }
                            }
                        }
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(80));
                }
                Err(_) => break,
            }
        }
    });

    Ok(MediaServerHandle { running, port })
}
