use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use andcity_nativo_pkg::{Trailer, encode_sfx_trailer, read_sfx_trailer};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Wraps a `Write + Seek` target so `ZipWriter` observes byte offset `0` starting at `base`.
struct OffsetZeroWriter<W> {
    inner: W,
    base: u64,
}

impl<W: Write> Write for OffsetZeroWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<W: Seek> Seek for OffsetZeroWriter<W> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let adjusted = match pos {
            SeekFrom::Start(n) => SeekFrom::Start(self.base + n),
            SeekFrom::Current(d) => SeekFrom::Current(d),
            SeekFrom::End(d) => SeekFrom::End(d),
        };
        let real = self.inner.seek(adjusted)?;
        real.checked_sub(self.base).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek before embedded payload start",
            )
        })
    }
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect_files(root, &path, out)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(io::Error::other)?
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, path));
        }
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 4 && args[1] == "--zip" {
        let stage_dir = PathBuf::from(&args[2]);
        let out_path = PathBuf::from(&args[3]);
        let mut files = Vec::new();
        collect_files(&stage_dir, &stage_dir, &mut files)
            .unwrap_or_else(|e| panic!("failed scanning {}: {e}", stage_dir.display()));
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let tmp_out = out_path.with_extension("zip.tmp");
        {
            let out_file = File::create(&tmp_out).expect("create temp zip");
            let writer = BufWriter::with_capacity(1024 * 1024, out_file);
            let opts = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .compression_level(Some(5))
                .large_file(true);
            let mut zip_writer = ZipWriter::new(writer);
            for (rel, path) in &files {
                let meta = fs::metadata(path).unwrap();
                zip_writer
                    .start_file(rel, opts.large_file(meta.len() >= 100 * 1024 * 1024))
                    .expect("start zip entry");
                let mut src = BufReader::with_capacity(512 * 1024, File::open(path).unwrap());
                io::copy(&mut src, &mut zip_writer).expect("compress entry");
            }
            let mut writer = zip_writer.finish().expect("finish zip");
            writer.flush().expect("flush zip");
        }
        if out_path.exists() {
            fs::remove_file(&out_path).unwrap();
        }
        fs::rename(&tmp_out, &out_path).unwrap();
        let archive = zip::ZipArchive::new(File::open(&out_path).unwrap()).expect("verify zip");
        println!("Verified ZIP {}: entries={}", out_path.display(), archive.len());
        return;
    }
    if args.len() != 4 {
        eprintln!("Usage: pack_installer <setup_stub.exe> <stage_dir> <output_setup.exe>");
        eprintln!("   or: pack_installer --zip <stage_dir> <output.zip>");
        std::process::exit(2);
    }
    let stub_path = PathBuf::from(&args[1]);
    let stage_dir = PathBuf::from(&args[2]);
    let out_path = PathBuf::from(&args[3]);

    let stub_bytes = fs::read(&stub_path)
        .unwrap_or_else(|e| panic!("failed reading stub {}: {e}", stub_path.display()));
    let mut files = Vec::new();
    collect_files(&stage_dir, &stage_dir, &mut files)
        .unwrap_or_else(|e| panic!("failed scanning {}: {e}", stage_dir.display()));

    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let tmp_out = out_path.with_extension("exe.tmp");
    {
        let out_file = File::create(&tmp_out).expect("create temp installer");
        let mut writer = BufWriter::with_capacity(1024 * 1024, out_file);
        writer.write_all(&stub_bytes).expect("write stub");
        writer.flush().expect("flush stub");

        let payload_offset = stub_bytes.len() as u64;
        let opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(5))
            .large_file(true);

        let zero_writer = OffsetZeroWriter {
            inner: writer,
            base: payload_offset,
        };
        let mut zip_writer = ZipWriter::new(zero_writer);
        let mut raw_total: u64 = 0;
        let count = files.len();
        for (idx, (rel, path)) in files.iter().enumerate() {
            let meta = fs::metadata(path).unwrap();
            raw_total += meta.len();
            if idx % 10 == 0 || meta.len() > 10_000_000 {
                println!(
                    "[{}/{}] packing {} ({:.2} MB)...",
                    idx + 1,
                    count,
                    rel,
                    meta.len() as f64 / (1024.0 * 1024.0)
                );
            }
            zip_writer
                .start_file(rel, opts.large_file(meta.len() >= 100 * 1024 * 1024))
                .expect("start zip entry");
            let mut src = BufReader::with_capacity(512 * 1024, File::open(path).unwrap());
            io::copy(&mut src, &mut zip_writer).expect("compress entry");
        }
        let zero_writer = zip_writer.finish().expect("finish zip");
        let mut writer = zero_writer.inner;
        writer.flush().expect("flush zip");

        let total_with_payload = writer.get_ref().metadata().unwrap().len();
        let payload_len = total_with_payload - payload_offset;
        let trailer = Trailer {
            payload_offset,
            payload_len,
        };
        writer
            .write_all(&encode_sfx_trailer(trailer))
            .expect("write trailer");
        writer.flush().expect("final flush");

        println!(
            "Packed {count} files: raw={:.2} MB -> installer={:.2} MB (offset={payload_offset}, payload={payload_len})",
            raw_total as f64 / (1024.0 * 1024.0),
            (total_with_payload + 24) as f64 / (1024.0 * 1024.0),
        );
    }

    // Retry briefly in case Windows Defender holds a transient scan lock on the newly closed PE temp file.
    let mut last_err = None;
    for attempt in 0..15 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        if out_path.exists()
            && let Err(e) = fs::remove_file(&out_path)
        {
            last_err = Some(e);
            continue;
        }
        match fs::rename(&tmp_out, &out_path) {
            Ok(()) => {
                last_err = None;
                break;
            }
            Err(e) => last_err = Some(e),
        }
    }
    if let Some(e) = last_err {
        panic!("failed to move {} -> {}: {e}", tmp_out.display(), out_path.display());
    }

    // Verify both trailer AND ZipArchive header validity immediately.
    let mut verify = File::open(&out_path).unwrap();
    let t = read_sfx_trailer(&mut verify).unwrap().expect("trailer missing");
    let sub = andcity_nativo_pkg::SubFileReader::new(verify, t).unwrap();
    let archive = zip::ZipArchive::new(sub).expect("embedded ZIP failed ZipArchive verification");
    println!(
        "Verified output {}: entries={} trailer offset={} len={}",
        out_path.display(),
        archive.len(),
        t.payload_offset,
        t.payload_len
    );
}
