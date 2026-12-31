use sha2::{Digest, Sha256};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

pub fn tcp_ping(host: &str, port: u16, timeout_ms: u64) -> Result<u128, String> {
    let addr = format!("{host}:{port}")
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .next()
        .ok_or_else(|| "DNS resolution returned no address".to_string())?;
    let t0 = Instant::now();
    TcpStream::connect_timeout(&addr, Duration::from_millis(timeout_ms))
        .map_err(|e| e.to_string())?;
    Ok(t0.elapsed().as_millis())
}

pub fn resolve_dns(host: &str) -> Result<Vec<String>, String> {
    let addrs = format!("{host}:80")
        .to_socket_addrs()
        .map_err(|e| e.to_string())?;
    Ok(addrs.map(|a| a.ip().to_string()).collect())
}

pub fn sha256_text(input: &str) -> String {
    let mut h = Sha256::new();
    h.update(input.as_bytes());
    format!("{:x}", h.finalize())
}

pub fn sha256_file(path: &std::path::Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    h.update(&bytes);
    Ok(format!("{:x}", h.finalize()))
}

pub fn scan_common_ports(host: &str) -> Vec<u16> {
    let ports = [21, 22, 25, 53, 80, 135, 443, 445, 3389, 8080];
    ports.into_iter().filter(|&p| tcp_ping(host, p, 250).is_ok()).collect()
}

pub fn pseudo_guid() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let h = sha256_text(&format!("{nanos}-{}", std::process::id()));
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}
