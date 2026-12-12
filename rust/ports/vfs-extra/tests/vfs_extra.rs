use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{Cursor, Read, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use vfs_extra::{
    AccessMode, DeviceList, DiskDir, DiskFile, FdFile, LzmaFile, O_APPEND, O_CREAT, O_EXCL,
    O_RDONLY, O_RDWR, O_TRUNC, O_WRONLY, OpenFlags, Opened, VDir, VFile, VfsType, ZipDir,
    find_first, find_next_available, is_absolute, make_absolute, open_archive, open_dir, open_file,
    open_path, read16_le, read32_le, readline, separate_path, up_directory, write16_le, write32_le,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let serial = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "mgba-vfs-extra-{}-{tag}-{serial}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn flags(bits: i32) -> OpenFlags {
    OpenFlags::from_c(bits)
}

fn write_all_vfs(file: &mut dyn VFile, data: &[u8]) {
    let mut written = 0;
    while written < data.len() {
        written += file.write(&data[written..]).unwrap();
    }
}

fn read_all(file: &mut dyn VFile) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buffer = [0u8; 7];
    loop {
        let read = file.read(&mut buffer).unwrap();
        if read == 0 {
            return out;
        }
        out.extend_from_slice(&buffer[..read]);
    }
}

fn binary_fixture() -> Vec<u8> {
    (0..=255u8).cycle().take(4096).collect()
}

fn write_zip_fixture(path: &Path, binary: &[u8]) {
    let file = File::create(path).unwrap();
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    writer.start_file("hello.txt", options).unwrap();
    writer.write_all(b"hello zip").unwrap();

    writer.start_file("nested/deep.bin", options).unwrap();
    writer.write_all(binary).unwrap();

    writer
        .start_file("Case.TXT", SimpleFileOptions::default())
        .unwrap();
    writer.write_all(b"upper").unwrap();

    writer
        .start_file("empty.bin", SimpleFileOptions::default())
        .unwrap();

    writer
        .add_directory("folder/", SimpleFileOptions::default())
        .unwrap();
    writer.finish().unwrap();
}

#[test]
fn zip_read_entries_and_lookup_semantics() {
    let temp = TempDir::new("zip-read");
    let path = temp.path().join("fixture.zip");
    let binary = binary_fixture();
    write_zip_fixture(&path, &binary);

    let mut dir = ZipDir::open_read(&path).unwrap();
    let mut names = BTreeSet::new();
    let mut kinds = BTreeSet::new();
    while let Some(entry) = dir.list_next() {
        names.insert(entry.name.clone());
        kinds.insert((entry.name, entry.kind));
    }
    assert_eq!(
        names,
        BTreeSet::from([
            "hello.txt".to_owned(),
            "nested/deep.bin".to_owned(),
            "Case.TXT".to_owned(),
            "empty.bin".to_owned(),
            "folder/".to_owned(),
        ])
    );
    assert!(kinds.contains(&("folder/".to_owned(), VfsType::Directory)));
    assert!(kinds.contains(&("hello.txt".to_owned(), VfsType::File)));

    // Full nested path, not just the basename.
    let mut nested = dir
        .open_file("nested/deep.bin", OpenFlags::READ_ONLY)
        .unwrap();
    assert_eq!(nested.size().unwrap(), binary.len() as u64);
    assert_eq!(read_all(nested.as_mut()), binary);
    assert!(dir.open_file("deep.bin", OpenFlags::READ_ONLY).is_none());

    // Exact, case-sensitive lookup, like libzip's zip_stat.
    assert!(dir.open_file("Case.TXT", OpenFlags::READ_ONLY).is_some());
    assert!(dir.open_file("case.txt", OpenFlags::READ_ONLY).is_none());
    assert!(dir.open_file("HELLO.TXT", OpenFlags::READ_ONLY).is_none());
    assert!(dir.open_file("missing.bin", OpenFlags::READ_ONLY).is_none());
    assert!(
        dir.open_file("hello.txt", OpenFlags::from_c(O_RDWR))
            .is_none()
    );
    assert!(
        dir.open_file("hello.txt", OpenFlags::from_c(O_WRONLY))
            .is_none()
    );

    // Compare every extracted entry against the zip crate's own extraction.
    let mut archive = ZipArchive::new(File::open(&path).unwrap()).unwrap();
    for name in ["hello.txt", "nested/deep.bin", "Case.TXT", "empty.bin"] {
        let mut ours = dir.open_file(name, OpenFlags::READ_ONLY).unwrap();
        let ours = read_all(ours.as_mut());
        let mut theirs = Vec::new();
        archive
            .by_name(name)
            .unwrap()
            .read_to_end(&mut theirs)
            .unwrap();
        assert_eq!(ours, theirs, "{name}");
    }
    assert_eq!(
        read_all(
            dir.open_file("nested/deep.bin", OpenFlags::READ_ONLY)
                .unwrap()
                .as_mut()
        ),
        binary
    );

    let empty = dir.open_file("empty.bin", OpenFlags::READ_ONLY).unwrap();
    assert_eq!(empty.size().unwrap(), 0);
    let folder = dir.open_file("folder/", OpenFlags::READ_ONLY).unwrap();
    assert_eq!(folder.size().unwrap(), 0);
    dir.close().unwrap();
}

#[test]
fn zip_read_file_seeks_and_rejects_writes() {
    let temp = TempDir::new("zip-seek");
    let path = temp.path().join("seek.zip");
    write_zip_fixture(&path, &binary_fixture());

    let mut dir = ZipDir::open_read(&path).unwrap();
    let mut file = dir.open_file("hello.txt", OpenFlags::READ_ONLY).unwrap();
    let mut head = [0u8; 5];
    assert_eq!(file.read(&mut head).unwrap(), 5);
    assert_eq!(&head, b"hello");
    assert_eq!(file.seek(SeekFrom::Start(0)).unwrap(), 0);
    assert_eq!(read_all(file.as_mut()), b"hello zip");
    assert_eq!(file.seek(SeekFrom::End(-3)).unwrap(), 6);
    assert_eq!(read_all(file.as_mut()), b"zip");
    assert_eq!(file.seek(SeekFrom::Start(1000)).unwrap(), 1000);
    let mut byte = [0u8; 1];
    assert_eq!(file.read(&mut byte).unwrap(), 0);
    assert!(file.seek(SeekFrom::Current(-2000)).is_err());
    assert!(file.write(b"x").is_err());
    assert!(file.sync().is_err());
    file.truncate(0).unwrap();
    file.close().unwrap();
    dir.close().unwrap();
}

#[test]
fn zip_write_creates_entries_and_appends() {
    let temp = TempDir::new("zip-write");
    let path = temp.path().join("created.zip");
    let write_flags = flags(O_WRONLY | O_CREAT | O_TRUNC);

    let mut dir = ZipDir::open(&path, write_flags).unwrap();
    assert!(dir.is_writable());
    let mut alpha = dir.open_file("a.txt", write_flags).unwrap();
    assert_eq!(alpha.write(b"alpha").unwrap(), 5);
    assert_eq!(alpha.size().unwrap(), 5);
    assert_eq!(alpha.seek(SeekFrom::Start(0)).unwrap(), 0);
    assert_eq!(read_all(alpha.as_mut()), b"alpha");
    alpha.close().unwrap();

    let mut nested = dir.open_file("sub/b.bin", write_flags).unwrap();
    write_all_vfs(nested.as_mut(), b"nested bytes");
    nested.close().unwrap();

    dir.open_file("empty-dir/", write_flags)
        .unwrap()
        .close()
        .unwrap();
    dir.close().unwrap();

    let mut read = ZipDir::open_read(&path).unwrap();
    let mut file = read.open_file("a.txt", OpenFlags::READ_ONLY).unwrap();
    assert_eq!(read_all(file.as_mut()), b"alpha");
    let mut file = read.open_file("sub/b.bin", OpenFlags::READ_ONLY).unwrap();
    assert_eq!(read_all(file.as_mut()), b"nested bytes");
    read.rewind();
    let mut names = BTreeSet::new();
    while let Some(entry) = read.list_next() {
        names.insert(entry.name);
    }
    assert!(names.contains("a.txt"));
    assert!(names.contains("sub/b.bin"));
    assert!(names.contains("empty-dir/"));
    read.close().unwrap();

    // The archive is valid for the zip crate as well.
    let mut archive = ZipArchive::new(File::open(&path).unwrap()).unwrap();
    let mut text = String::new();
    archive
        .by_name("a.txt")
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "alpha");

    // Append without O_TRUNC keeps existing entries.
    let mut append = ZipDir::open(&path, flags(O_WRONLY | O_CREAT)).unwrap();
    let mut extra = append.open_file("c.txt", flags(O_WRONLY)).unwrap();
    write_all_vfs(extra.as_mut(), b"appended");
    extra.close().unwrap();
    append.close().unwrap();

    let mut read = ZipDir::open_read(&path).unwrap();
    let mut file = read.open_file("a.txt", OpenFlags::READ_ONLY).unwrap();
    assert_eq!(read_all(file.as_mut()), b"alpha");
    let mut file = read.open_file("c.txt", OpenFlags::READ_ONLY).unwrap();
    assert_eq!(read_all(file.as_mut()), b"appended");
    read.close().unwrap();
}

#[test]
fn zip_open_modes_and_errors() {
    let temp = TempDir::new("zip-errors");
    let missing = temp.path().join("missing.zip");
    assert!(ZipDir::open(&missing, OpenFlags::READ_ONLY).is_err());
    assert!(ZipDir::open(&missing, flags(O_WRONLY)).is_err());
    assert!(ZipDir::open(&missing, flags(O_RDWR)).is_err());

    let invalid = temp.path().join("invalid.zip");
    fs::write(&invalid, b"not a zip").unwrap();
    assert!(ZipDir::open_read(&invalid).is_err());

    let path = temp.path().join("exclusive.zip");
    fs::write(&path, b"").unwrap();
    assert!(ZipDir::open(&path, flags(O_WRONLY | O_CREAT | O_EXCL)).is_err());

    let read = ZipDir::open_read(&invalid);
    assert!(read.is_err());
}

#[test]
fn lzma_decompresses_and_seeks() {
    let temp = TempDir::new("lzma");
    let path = temp.path().join("payload.lzma");
    let data = binary_fixture().repeat(3);
    let mut compressed = Vec::new();
    lzma_rs::lzma_compress(&mut Cursor::new(&data), &mut compressed).unwrap();
    fs::write(&path, &compressed).unwrap();

    let mut file = LzmaFile::open(&path).unwrap();
    assert_eq!(file.size().unwrap(), data.len() as u64);
    assert_eq!(read_all(&mut file), data);
    assert_eq!(file.seek(SeekFrom::Start(17)).unwrap(), 17);
    let mut slice = [0u8; 31];
    assert_eq!(file.read(&mut slice).unwrap(), 31);
    assert_eq!(&slice, &data[17..48]);
    assert!(file.write(b"x").is_err());
    assert!(file.truncate(0).is_err());
    assert_eq!(file.as_slice(), data.as_slice());
    file.close().unwrap();

    // Compare against a direct lzma-rs decode of the same fixture.
    let mut direct = Vec::new();
    lzma_rs::lzma_decompress(&mut Cursor::new(&compressed), &mut direct).unwrap();
    assert_eq!(direct, data);

    let corrupt = temp.path().join("corrupt.lzma");
    fs::write(&corrupt, b"definitely not lzma").unwrap();
    assert!(LzmaFile::open(&corrupt).is_err());
    assert!(LzmaFile::from_bytes(b"").is_err());
}

#[test]
fn dirent_lists_opens_creates_and_deletes() {
    let temp = TempDir::new("dirent");
    fs::write(temp.path().join("a.txt"), b"alpha").unwrap();
    fs::create_dir(temp.path().join("sub")).unwrap();
    fs::write(temp.path().join("sub").join("nested.bin"), [1, 2, 3]).unwrap();

    let mut dir = DiskDir::open(temp.path()).unwrap();
    dir.rewind();
    let mut names = BTreeSet::new();
    let mut kinds = BTreeSet::new();
    while let Some(entry) = dir.list_next() {
        names.insert(entry.name.clone());
        kinds.insert((entry.name, entry.kind));
    }
    assert_eq!(
        names,
        BTreeSet::from(["a.txt".to_owned(), "sub".to_owned()])
    );
    assert!(kinds.contains(&("sub".to_owned(), VfsType::Directory)));
    assert!(kinds.contains(&("a.txt".to_owned(), VfsType::File)));

    let mut file = dir.open_file("a.txt", OpenFlags::READ_ONLY).unwrap();
    assert_eq!(read_all(file.as_mut()), b"alpha");
    file.close().unwrap();
    assert!(dir.open_file("missing", OpenFlags::READ_ONLY).is_none());

    let mut sub = dir.open_dir("sub").unwrap();
    let entry = sub.list_next().unwrap();
    assert_eq!(entry.name, "nested.bin");
    sub.close().unwrap();

    let mut created = dir
        .open_file("new.bin", flags(O_WRONLY | O_CREAT | O_TRUNC))
        .unwrap();
    write_all_vfs(created.as_mut(), b"created");
    created.close().unwrap();
    assert_eq!(fs::read(temp.path().join("new.bin")).unwrap(), b"created");
    assert!(dir.delete_file("new.bin"));
    assert!(!temp.path().join("new.bin").exists());
    assert!(!dir.delete_file("new.bin"));

    assert!(vfs_extra::create_dir(temp.path().join("created-dir")));
    assert!(vfs_extra::create_dir(temp.path().join("created-dir")));
    assert!(temp.path().join("created-dir").is_dir());
    dir.close().unwrap();

    assert!(DiskDir::open(temp.path().join("a.txt")).is_err());
}

#[test]
fn disk_file_matches_vfile_open_semantics() {
    let temp = TempDir::new("disk-file");
    let path = temp.path().join("disk.bin");

    // "r+b" creates a missing file.
    let mut file = DiskFile::open(&path, OpenFlags::from_c(O_RDWR)).unwrap();
    assert_eq!(file.size().unwrap(), 0);
    write_all_vfs(&mut file, b"0123456789");
    assert_eq!(file.size().unwrap(), 10);
    // _vffTruncate only grows.
    file.truncate(5).unwrap();
    assert_eq!(file.size().unwrap(), 10);
    file.truncate(20).unwrap();
    assert_eq!(file.size().unwrap(), 20);
    file.close().unwrap();

    // "wb" creates even without O_CREAT.
    let mut file = DiskFile::open(&path, OpenFlags::WRITE_ONLY).unwrap();
    write_all_vfs(&mut file, b"x");
    assert_eq!(file.size().unwrap(), 1);
    file.close().unwrap();
}

#[test]
fn fd_file_has_lseek_and_ftruncate_semantics() {
    let temp = TempDir::new("fd");
    let path = temp.path().join("fd.bin");

    assert!(FdFile::open(&path, OpenFlags::READ_ONLY).is_err());
    let mut file = FdFile::open(&path, flags(O_RDWR | O_CREAT | O_EXCL)).unwrap();
    assert_eq!(file.write(b"abc").unwrap(), 3);
    assert_eq!(file.size().unwrap(), 3);
    assert_eq!(file.seek(SeekFrom::Start(0)).unwrap(), 0);
    let mut buff = [0u8; 3];
    assert_eq!(file.read(&mut buff).unwrap(), 3);
    assert_eq!(&buff, b"abc");

    // lseek past EOF does not extend until a write happens.
    assert_eq!(file.seek(SeekFrom::End(10)).unwrap(), 13);
    assert_eq!(file.size().unwrap(), 3);
    assert_eq!(file.write(b"X").unwrap(), 1);
    assert_eq!(file.size().unwrap(), 14);
    assert_eq!(file.seek(SeekFrom::Start(3)).unwrap(), 3);
    let mut gap = [1u8; 10];
    assert_eq!(file.read(&mut gap).unwrap(), 10);
    assert_eq!(gap, [0; 10]);

    file.truncate(2).unwrap();
    assert_eq!(file.size().unwrap(), 2);
    assert_eq!(file.seek(SeekFrom::Start(0)).unwrap(), 0);
    let mut short = [0u8; 5];
    assert_eq!(file.read(&mut short).unwrap(), 2);
    assert_eq!(&short[..2], b"ab");
    file.sync().unwrap();
    file.close().unwrap();

    assert!(FdFile::open(&path, flags(O_WRONLY | O_CREAT | O_EXCL)).is_err());
    let wrapped = FdFile::from_file(File::open(&path).unwrap()).unwrap();
    assert_eq!(wrapped.size().unwrap(), 2);
}

#[test]
fn devlist_parses_text_and_delegates_open_dir() {
    let devices = DeviceList::from_text("\u{feff}dev1:\n\n# comment\ndev2:\n  dev3:  \n");
    assert_eq!(devices.names(), ["dev1:", "dev2:", "dev3:"]);

    let mut devices = DeviceList::from_text("dev1:\ndev2:\n");
    let first = devices.list_next().unwrap();
    assert_eq!(first.name, "dev1:");
    assert_eq!(first.kind, VfsType::Directory);
    assert_eq!(devices.list_next().unwrap().name, "dev2:");
    assert!(devices.list_next().is_none());
    devices.rewind();
    assert_eq!(devices.list_next().unwrap().name, "dev1:");
    assert!(devices.open_file("dev1:", OpenFlags::READ_ONLY).is_none());
    assert!(!devices.delete_file("dev1:"));
    devices.close().unwrap();

    let temp = TempDir::new("devlist");
    fs::write(temp.path().join("entry.txt"), b"data").unwrap();
    let blob = format!("{}\n", temp.path().display());
    let mut devices = DeviceList::from_text(&blob);
    let listed = devices.list_next().unwrap();
    assert_eq!(listed.name, blob.trim_end());
    devices.rewind();
    let name = devices.list_next().unwrap().name;
    let mut opened = devices.open_dir(&name).unwrap();
    let mut names = BTreeSet::new();
    while let Some(entry) = opened.list_next() {
        names.insert(entry.name);
    }
    assert!(names.contains("entry.txt"));

    let list_file = temp.path().join("devices.devlist");
    fs::write(&list_file, "one:\ntwo:\n").unwrap();
    let mut from_file = DeviceList::open(&list_file).unwrap();
    assert_eq!(from_file.list_next().unwrap().name, "one:");
    from_file.close().unwrap();
}

#[test]
fn dispatcher_selects_by_extension() {
    let temp = TempDir::new("dispatcher");
    let plain = temp.path().join("plain.bin");
    fs::write(&plain, b"plain").unwrap();

    match open_path(&plain, OpenFlags::READ_ONLY).unwrap() {
        Opened::File(mut file) => assert_eq!(read_all(file.as_mut()), b"plain"),
        Opened::Dir(_) => panic!("plain file opened as a directory"),
    }
    match open_path(temp.path(), OpenFlags::READ_ONLY).unwrap() {
        Opened::Dir(_) => {}
        Opened::File(_) => panic!("directory opened as a file"),
    }

    let zip_path = temp.path().join("archive.ZIP");
    write_zip_fixture(&zip_path, &binary_fixture());
    match open_path(&zip_path, OpenFlags::READ_ONLY).unwrap() {
        Opened::Dir(mut dir) => {
            let file = dir.open_file("hello.txt", OpenFlags::READ_ONLY).unwrap();
            drop(file);
        }
        Opened::File(_) => panic!("zip opened as a file"),
    }
    assert!(open_dir(&zip_path).is_ok());
    assert!(open_archive(&zip_path, OpenFlags::READ_ONLY).is_ok());

    // VFileOpen stays raw: the zip bytes, not an archive.
    let mut raw = open_file(&zip_path, OpenFlags::READ_ONLY).unwrap();
    assert_eq!(read_all(&mut raw), fs::read(&zip_path).unwrap());

    let lzma_path = temp.path().join("payload.lzma");
    let data = b"lzma dispatcher payload".repeat(20);
    let mut compressed = Vec::new();
    lzma_rs::lzma_compress(&mut Cursor::new(&data), &mut compressed).unwrap();
    fs::write(&lzma_path, &compressed).unwrap();
    match open_path(&lzma_path, OpenFlags::READ_ONLY).unwrap() {
        Opened::File(mut file) => assert_eq!(read_all(file.as_mut()), data),
        Opened::Dir(_) => panic!("lzma opened as a directory"),
    }
    assert!(open_archive(&lzma_path, OpenFlags::READ_ONLY).is_err());
    assert!(open_path(&lzma_path, OpenFlags::WRITE_ONLY).is_err());

    let dev_path = temp.path().join("devices.devlist");
    fs::write(&dev_path, "dev:\n").unwrap();
    match open_path(&dev_path, OpenFlags::READ_ONLY).unwrap() {
        Opened::Dir(mut dir) => assert_eq!(dir.list_next().unwrap().name, "dev:"),
        Opened::File(_) => panic!("devlist opened as a file"),
    }

    assert!(open_path(temp.path().join("none.bin"), OpenFlags::READ_ONLY).is_err());
    assert!(
        open_path(&plain, OpenFlags::from_c(3)).is_err(),
        "invalid O_ACCMODE must be rejected"
    );
}

#[test]
fn open_flags_map_to_access_modes() {
    assert_eq!(OpenFlags::READ_ONLY.access(), Some(AccessMode::ReadOnly));
    assert_eq!(OpenFlags::WRITE_ONLY.access(), Some(AccessMode::WriteOnly));
    assert_eq!(OpenFlags::READ_WRITE.access(), Some(AccessMode::ReadWrite));
    assert_eq!(flags(3).access(), None);

    let write_flags = flags(O_WRONLY | O_CREAT | O_TRUNC | O_APPEND | O_EXCL);
    assert_eq!(write_flags.access(), Some(AccessMode::WriteOnly));
    assert!(write_flags.contains(O_CREAT));
    assert!(write_flags.contains(O_TRUNC));
    assert!(write_flags.contains(O_EXCL));
    assert!(write_flags.contains(O_APPEND));
    assert_eq!(write_flags.with(0x8000).bits(), write_flags.bits() | 0x8000);
    assert_eq!(i32::from(write_flags), write_flags.bits());
    assert_eq!(
        flags(O_RDONLY | O_RDWR).access(),
        Some(AccessMode::ReadWrite)
    );
}

#[test]
fn path_helpers_match_the_c_shapes() {
    let parts = separate_path("foo/bar.txt");
    assert_eq!(parts.dirname, "foo");
    assert_eq!(parts.basename, "bar");
    assert_eq!(parts.extension, "txt");

    assert_eq!(separate_path("foo").dirname, ".");
    let parts = separate_path("/foo");
    assert_eq!(parts.dirname, "/");
    assert_eq!(parts.basename, "foo");
    assert_eq!(parts.extension, "");
    let parts = separate_path("a.b/c");
    assert_eq!(parts.dirname, "a.b");
    assert_eq!(parts.basename, "c");
    assert_eq!(parts.extension, "");
    let parts = separate_path(".bashrc");
    assert_eq!(parts.basename, "");
    assert_eq!(parts.extension, "bashrc");
    let parts = separate_path("archive.tar.gz");
    assert_eq!(parts.basename, "archive.tar");
    assert_eq!(parts.extension, "gz");
    assert_eq!(separate_path("").dirname, ".");

    let temp = TempDir::new("paths");
    assert!(is_absolute(temp.path()));
    assert!(!is_absolute("relative/path"));
    assert!(!is_absolute(""));

    let absolute = make_absolute("child/file.txt", temp.path());
    assert!(is_absolute(&absolute));
    assert!(absolute.ends_with("child/file.txt"));

    let mut path = PathBuf::from("a/b");
    assert!(up_directory(&mut path));
    assert_eq!(path, PathBuf::from("a"));
    assert!(!up_directory(&mut path));
    assert_eq!(path, PathBuf::from("a"));

    let mut root = temp.path().to_path_buf();
    while up_directory(&mut root) {}
    assert!(is_absolute(&root));
}

#[test]
fn file_helpers_read_lines_and_little_endian() {
    let temp = TempDir::new("helpers");
    let path = temp.path().join("lines.txt");
    fs::write(&path, b"one\ntwo").unwrap();
    let mut file = DiskFile::open(&path, OpenFlags::READ_ONLY).unwrap();

    let mut line = [0u8; 8];
    assert_eq!(readline(&mut file, &mut line).unwrap(), 4);
    assert_eq!(&line[..5], b"one\n\0");
    assert_eq!(readline(&mut file, &mut line).unwrap(), 3);
    assert_eq!(&line[..4], b"two\0");
    assert_eq!(readline(&mut file, &mut line).unwrap(), 0);
    assert_eq!(readline(&mut file, &mut []).unwrap(), 0);
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut small = [0u8; 3];
    assert_eq!(readline(&mut file, &mut small).unwrap(), 2);
    assert_eq!(&small, b"on\0");
    file.close().unwrap();

    let value = temp.path().join("values.bin");
    let mut file = DiskFile::open(&value, flags(O_RDWR | O_CREAT | O_TRUNC)).unwrap();
    assert_eq!(write32_le(&mut file, 0x1122_3344).unwrap(), 4);
    assert_eq!(write16_le(&mut file, 0x5566).unwrap(), 2);
    file.seek(SeekFrom::Start(0)).unwrap();
    assert_eq!(read32_le(&mut file).unwrap(), Some(0x1122_3344));
    assert_eq!(read16_le(&mut file).unwrap(), Some(0x5566));
    assert_eq!(read32_le(&mut file).unwrap(), None);
    assert_eq!(read16_le(&mut file).unwrap(), None);
    file.close().unwrap();
}

#[test]
fn directory_helpers_find_and_number_files() {
    let temp = TempDir::new("find");
    fs::write(temp.path().join("aaa.bin"), b"no").unwrap();
    fs::write(temp.path().join("bbb.bin"), b"yes").unwrap();
    fs::write(temp.path().join("shot.png"), b"0").unwrap();
    fs::write(temp.path().join("shot-1.png"), b"1").unwrap();
    fs::write(temp.path().join("shot-3.png"), b"3").unwrap();
    fs::write(temp.path().join("other.png"), b"other").unwrap();

    let mut dir = DiskDir::open(temp.path()).unwrap();
    let mut found = find_first(&mut dir, |file| file.size().ok() == Some(3)).unwrap();
    assert_eq!(read_all(found.as_mut()), b"yes");
    found.close().unwrap();

    let mut next = find_next_available(
        &mut dir,
        "shot",
        "-",
        ".png",
        flags(O_WRONLY | O_CREAT | O_TRUNC),
    )
    .unwrap();
    write_all_vfs(next.as_mut(), b"4");
    next.close().unwrap();
    assert_eq!(fs::read(temp.path().join("shot-4.png")).unwrap(), b"4");

    let none = find_first(&mut dir, |_| false);
    assert!(none.is_none());
    dir.close().unwrap();
}
