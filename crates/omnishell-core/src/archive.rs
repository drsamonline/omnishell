use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ArchiveEntry {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
}

pub fn list_zip(zip_path: &Path) -> Result<Vec<ArchiveEntry>, String> {
    let f = File::open(zip_path).map_err(|e| e.to_string())?;
    let mut arc = ZipArchive::new(f).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(arc.len());
    for i in 0..arc.len() {
        let item = arc.by_index(i).map_err(|e| e.to_string())?;
        out.push(ArchiveEntry {
            name: item.name().to_string(),
            size: item.size(),
            is_dir: item.is_dir(),
        });
    }
    Ok(out)
}

pub fn pack_zip(src_path: &Path, dst_zip: &Path) -> Result<usize, String> {
    let f = File::create(dst_zip).map_err(|e| e.to_string())?;
    let mut zw = ZipWriter::new(f);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut count = 0usize;
    let base = src_path.parent().unwrap_or(src_path);
    for entry in WalkDir::new(src_path).into_iter().filter_map(|e| e.ok()) {
        let p = entry.path();
        let rel = p.strip_prefix(base).unwrap_or(p).to_string_lossy().replace('\\', "/");
        if entry.file_type().is_dir() {
            let _ = zw.add_directory(&rel, opts);
        } else if entry.file_type().is_file() {
            zw.start_file(&rel, opts).map_err(|e| e.to_string())?;
            let mut rf = File::open(p).map_err(|e| e.to_string())?;
            let mut buf = Vec::new();
            rf.read_to_end(&mut buf).map_err(|e| e.to_string())?;
            zw.write_all(&buf).map_err(|e| e.to_string())?;
            count += 1;
        }
    }
    zw.finish().map_err(|e| e.to_string())?;
    Ok(count)
}

pub fn extract_zip(zip_path: &Path, dst_dir: &Path) -> Result<usize, String> {
    let f = File::open(zip_path).map_err(|e| e.to_string())?;
    let mut arc = ZipArchive::new(f).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dst_dir).map_err(|e| e.to_string())?;
    let mut count = 0usize;
    for i in 0..arc.len() {
        let mut item = arc.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = item.enclosed_name() else { continue; };
        let out_path = dst_dir.join(rel);
        if item.is_dir() {
            std::fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
        } else {
            if let Some(p) = out_path.parent() {
                std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            let mut wf = File::create(&out_path).map_err(|e| e.to_string())?;
            std::io::copy(&mut item, &mut wf).map_err(|e| e.to_string())?;
            count += 1;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_zip_roundtrip() {
        let tmp = std::env::temp_dir().join("omnishell_core_zip_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let src = tmp.join("src");
        let out = tmp.join("out");
        let zip_f = tmp.join("test.zip");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("hello.txt"), b"omnishell-zip-ok").unwrap();
        assert_eq!(pack_zip(&src, &zip_f).unwrap(), 1);
        let listed = list_zip(&zip_f).unwrap();
        assert!(listed.iter().any(|e| e.name.ends_with("hello.txt")));
        assert_eq!(extract_zip(&zip_f, &out).unwrap(), 1);
        assert_eq!(std::fs::read_to_string(out.join("src").join("hello.txt")).unwrap(), "omnishell-zip-ok");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
