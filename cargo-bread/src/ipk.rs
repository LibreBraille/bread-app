//! The `.ipk` opkg installs, as Cellshock's packages are made: a gzip tar of `debian-binary`,
//! `control.tar.gz` and `data.tar.gz`, deterministic (root-owned, time 0, sorted), so the same
//! input gives the same package.
use flate2::{write::GzEncoder, Compression, GzBuilder};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;

/// Files by path (relative, `/`-separated), with their contents and mode.
pub type Files = BTreeMap<String, (Vec<u8>, u32)>;

/// A gzip tar of FILES, with their parent directories (mode 755) first.
pub fn archive(files: &Files) -> Result<Vec<u8>, String> {
    let mut tar = Vec::new();
    let mut dirs = BTreeSet::new();
    for name in files.keys() {
        let mut parent = name.as_str();
        while let Some(i) = parent.rfind('/') { parent = &parent[..i]; dirs.insert(parent.to_string()); }
    }
    for dir in &dirs { header(&mut tar, &format!("./{dir}/"), 0o755, 0, b'5')?; }
    for (name, (data, mode)) in files {
        header(&mut tar, &format!("./{name}"), *mode, data.len() as u64, b'0')?;
        tar.extend_from_slice(data);
        tar.resize(tar.len().next_multiple_of(512), 0);
    }
    tar.resize(tar.len() + 1024, 0);
    let mut gz: GzEncoder<Vec<u8>> = GzBuilder::new().mtime(0).write(Vec::new(), Compression::best());
    gz.write_all(&tar).map_err(|e| e.to_string())?;
    gz.finish().map_err(|e| e.to_string())
}

/// The package: CONTROL (its control file and scripts) and DATA (what goes on the reader).
pub fn package(control: &Files, data: &Files) -> Result<Vec<u8>, String> {
    let mut outer = Files::new();
    outer.insert("debian-binary".into(), (b"2.0\n".to_vec(), 0o644));
    outer.insert("control.tar.gz".into(), (archive(control)?, 0o644));
    outer.insert("data.tar.gz".into(), (archive(data)?, 0o644));
    archive(&outer)
}

/// A ustar header; a name past 100 bytes is split into its prefix field.
fn header(out: &mut Vec<u8>, name: &str, mode: u32, size: u64, kind: u8) -> Result<(), String> {
    let mut h = [0u8; 512];
    // The split is at a `/` with something after it: a directory's own trailing one won't do.
    let (prefix, rest) = if name.len() <= 100 { ("", name) } else {
        let split = name[..name.len().min(156) - 1].rfind('/').filter(|&i| name.len() - i - 1 <= 100)
            .ok_or_else(|| format!("path too long for a tar: {name}"))?;
        (&name[..split], &name[split + 1..])
    };
    h[..rest.len()].copy_from_slice(rest.as_bytes());
    octal(&mut h[100..108], mode as u64);
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], size);
    octal(&mut h[136..148], 0);
    h[156] = kind;
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
    h[148..156].fill(b' ');
    let sum: u32 = h.iter().map(|&b| b as u32).sum();
    octal(&mut h[148..155], sum as u64);
    out.extend_from_slice(&h);
    Ok(())
}

/// Zero-padded octal, NUL-terminated, filling FIELD.
fn octal(field: &mut [u8], value: u64) {
    let width = field.len() - 1;
    field[..width].copy_from_slice(format!("{value:0width$o}").as_bytes());
    field[width] = 0;
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::GzDecoder;
    use std::io::Read;

    /// (name, mode, kind, contents) of each member, read back.
    pub fn members(gz: &[u8]) -> Vec<(String, u32, u8, Vec<u8>)> {
        let mut tar = Vec::new();
        GzDecoder::new(gz).read_to_end(&mut tar).unwrap();
        let mut out = Vec::new();
        let mut at = 0;
        while at + 512 <= tar.len() && tar[at] != 0 {
            let h = &tar[at..at + 512];
            let field = |r: std::ops::Range<usize>| String::from_utf8(h[r].iter().take_while(|&&b| b != 0).copied().collect()).unwrap();
            let num = |r: std::ops::Range<usize>| u64::from_str_radix(field(r).trim(), 8).unwrap();
            let sum: u32 = h.iter().enumerate().map(|(i, &b)| if (148..156).contains(&i) { 32 } else { b as u32 }).sum();
            assert_eq!(num(148..155), sum as u64, "checksum");
            let prefix = field(345..500);
            let name = if prefix.is_empty() { field(0..100) } else { format!("{prefix}/{}", field(0..100)) };
            let size = num(124..136) as usize;
            out.push((name, num(100..108) as u32, h[156], tar[at + 512..at + 512 + size].to_vec()));
            at += 512 + size.next_multiple_of(512);
        }
        out
    }

    #[test]
    fn archives_are_deterministic_with_directories_first() {
        let mut files = Files::new();
        files.insert("opt/lib/notes/notes".into(), (b"binary".to_vec(), 0o755));
        files.insert("opt/etc/init.d/S81notes".into(), (b"#!/bin/sh\n".to_vec(), 0o755));
        let gz = archive(&files).unwrap();
        assert_eq!(gz, archive(&files).unwrap());
        let names: Vec<_> = members(&gz).into_iter().map(|(n, m, k, _)| (n, m, k)).collect();
        assert_eq!(names, [
            ("./opt/".into(), 0o755, b'5'), ("./opt/etc/".into(), 0o755, b'5'), ("./opt/etc/init.d/".into(), 0o755, b'5'),
            ("./opt/lib/".into(), 0o755, b'5'), ("./opt/lib/notes/".into(), 0o755, b'5'),
            ("./opt/etc/init.d/S81notes".into(), 0o755, b'0'), ("./opt/lib/notes/notes".into(), 0o755, b'0'),
        ]);
        assert_eq!(&gz[4..8], &[0, 0, 0, 0], "gzip time 0");
    }

    #[test]
    fn long_names_use_the_prefix() {
        let long = format!("opt/lib/notes/{}/file.txt", "d".repeat(90));
        let mut files = Files::new();
        files.insert(long.clone(), (b"x".to_vec(), 0o644));
        let names: Vec<_> = members(&archive(&files).unwrap()).into_iter().map(|(n, _, _, d)| (n, d)).collect();
        assert!(names.contains(&(format!("./{long}"), b"x".to_vec())), "{names:?}");
        assert!(names.contains(&(format!("./opt/lib/notes/{}/", "d".repeat(90)), vec![])), "{names:?}");
    }

    #[test]
    fn a_package_holds_its_three_members() {
        let mut control = Files::new();
        control.insert("control".into(), (b"Package: notes\n".to_vec(), 0o644));
        let ipk = package(&control, &Files::new()).unwrap();
        let names: Vec<_> = members(&ipk).into_iter().map(|(n, ..)| n).collect();
        assert_eq!(names, ["./control.tar.gz", "./data.tar.gz", "./debian-binary"]);
    }
}
