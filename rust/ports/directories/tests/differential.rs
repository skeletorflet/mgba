use std::ffi::{CString, c_char, c_void};
use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use directories::{
    CoreOptions, DirEntry, DirectorySet, DiskDir, DiskFile, O_CREAT, O_RDONLY, O_RDWR, Slot,
    SlotState, VDir, VFile, VfsType,
};

unsafe extern "C" {
    fn oracle_dirs_new() -> *mut c_void;
    fn oracle_dirs_free(handle: *mut c_void);
    fn oracle_dirs_attach_base(handle: *mut c_void, path: *const c_char) -> i32;
    fn oracle_dirs_detach_base(handle: *mut c_void);
    fn oracle_dirs_deinit(handle: *mut c_void);
    fn oracle_dirs_open_path(
        handle: *mut c_void,
        path: *const c_char,
        filter_mode: i32,
        out: *mut c_char,
        out_size: usize,
    ) -> i32;
    fn oracle_dirs_open_suffix(
        handle: *mut c_void,
        slot: i32,
        suffix: *const c_char,
        mode: i32,
        out: *mut c_char,
        out_size: usize,
    ) -> i32;
    fn oracle_dirs_write_suffix(
        handle: *mut c_void,
        slot: i32,
        suffix: *const c_char,
        mode: i32,
        data: *const c_void,
        size: usize,
    ) -> i32;
    fn oracle_dirs_open_in(
        handle: *mut c_void,
        slot: i32,
        name: *const c_char,
        mode: i32,
        out: *mut c_char,
        out_size: usize,
    ) -> i32;
    fn oracle_dirs_slot_state(handle: *mut c_void, slot: i32) -> i32;
    fn oracle_dirs_base_name(handle: *mut c_void, out: *mut c_char, out_size: usize) -> i32;
    fn oracle_dirs_map_options(
        handle: *mut c_void,
        savegame: *const c_char,
        savestate: *const c_char,
        screenshot: *const c_char,
        patch: *const c_char,
        cheats: *const c_char,
    );
}

const SLOTS: [(i32, Slot); 7] = [
    (0, Slot::Base),
    (1, Slot::Archive),
    (2, Slot::Save),
    (3, Slot::Patch),
    (4, Slot::State),
    (5, Slot::Screenshot),
    (6, Slot::Cheats),
];

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "mgba-directories-{label}-{}-{stamp}-{id}",
            process::id()
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn forward(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn c_path(path: &Path) -> CString {
    CString::new(forward(path)).expect("path has no NUL")
}

fn c_text(text: &str) -> CString {
    CString::new(text).expect("text has no NUL")
}

fn rust_state(state: SlotState) -> i32 {
    match state {
        SlotState::Absent => -1,
        SlotState::Present => 0,
        SlotState::Base => 1,
    }
}

fn oracle_close(handle: *mut c_void) {
    unsafe { oracle_dirs_free(handle) };
}

fn oracle_open_path(handle: *mut c_void, path: &Path, filter_mode: i32) -> Option<Vec<u8>> {
    let path = c_path(path);
    let mut buffer = vec![0u8; 4096];
    let read = unsafe {
        oracle_dirs_open_path(
            handle,
            path.as_ptr(),
            filter_mode,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
        )
    };
    if read < 0 {
        None
    } else {
        buffer.truncate(read as usize);
        Some(buffer)
    }
}

fn oracle_open_in(handle: *mut c_void, slot: i32, name: &str, mode: i32) -> Option<Vec<u8>> {
    let name = c_text(name);
    let mut buffer = vec![0u8; 4096];
    let read = unsafe {
        oracle_dirs_open_in(
            handle,
            slot,
            name.as_ptr(),
            mode,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
        )
    };
    if read < 0 {
        None
    } else {
        buffer.truncate(read as usize);
        Some(buffer)
    }
}

fn oracle_open_suffix(handle: *mut c_void, slot: i32, suffix: &str, mode: i32) -> Option<Vec<u8>> {
    let suffix = c_text(suffix);
    let mut buffer = vec![0u8; 4096];
    let read = unsafe {
        oracle_dirs_open_suffix(
            handle,
            slot,
            suffix.as_ptr(),
            mode,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
        )
    };
    if read < 0 {
        None
    } else {
        buffer.truncate(read as usize);
        Some(buffer)
    }
}

fn oracle_write_suffix(
    handle: *mut c_void,
    slot: i32,
    suffix: &str,
    mode: i32,
    data: &[u8],
) -> i32 {
    let suffix = c_text(suffix);
    unsafe {
        oracle_dirs_write_suffix(
            handle,
            slot,
            suffix.as_ptr(),
            mode,
            data.as_ptr().cast(),
            data.len(),
        )
    }
}

fn oracle_base_name(handle: *mut c_void) -> String {
    let mut buffer = vec![0u8; 4096];
    let len = unsafe { oracle_dirs_base_name(handle, buffer.as_mut_ptr().cast(), buffer.len()) };
    buffer.truncate(len.max(0) as usize);
    String::from_utf8(buffer).expect("base name is UTF-8")
}

fn rust_open_in(dirs: &mut DirectorySet, slot: Slot, name: &str, mode: i32) -> Option<Vec<u8>> {
    let mut file = dirs.open_in(slot, name, mode)?;
    Some(file.read_to_end())
}

fn rust_open_suffix(
    dirs: &mut DirectorySet,
    slot: Slot,
    suffix: &str,
    mode: i32,
) -> Option<Vec<u8>> {
    let mut file = dirs.open_suffix_slot(slot, suffix, mode)?;
    Some(file.read_to_end())
}

fn assert_states(handle: *mut c_void, dirs: &DirectorySet) {
    for (code, slot) in SLOTS {
        assert_eq!(
            unsafe { oracle_dirs_slot_state(handle, code) },
            rust_state(dirs.slot_state(slot)),
            "slot {slot:?} differs"
        );
    }
}

#[test]
fn open_path_and_suffix_match_oracle() {
    let temp = TempDir::new("open");
    fs::write(temp.join("game.gba"), b"ROMDATA").expect("write rom");
    fs::write(temp.join("game.sav"), b"SAVEFILE").expect("write save");
    fs::write(temp.join("game.cheats"), b"CHEATS").expect("write cheats");
    let rom = temp.join("game.gba");

    let handle = unsafe { oracle_dirs_new() };
    let mut dirs = DirectorySet::new();

    let expected = b"ROMDATA".to_vec();
    assert_eq!(oracle_open_path(handle, &rom, 0), Some(expected.clone()));
    let mut file = dirs
        .open_path(&forward(&rom), None)
        .expect("Rust opens the ROM");
    assert_eq!(file.read_to_end(), expected);
    file.close();

    assert_eq!(oracle_base_name(handle), dirs.base_name());
    assert_eq!(dirs.base_name(), "game");
    assert_states(handle, &dirs);
    assert_eq!(dirs.slot_state(Slot::Base), SlotState::Base);
    assert_eq!(dirs.slot_state(Slot::Save), SlotState::Base);
    assert_eq!(dirs.slot_state(Slot::Archive), SlotState::Absent);

    for (code, slot) in [(0, Slot::Base), (2, Slot::Save)] {
        assert_eq!(
            oracle_open_suffix(handle, code, ".sav", O_RDONLY),
            rust_open_suffix(&mut dirs, slot, ".sav", O_RDONLY)
        );
    }
    assert_eq!(
        oracle_open_in(handle, 2, "game.cheats", O_RDONLY),
        rust_open_in(&mut dirs, Slot::Save, "game.cheats", O_RDONLY)
    );
    assert_eq!(
        oracle_open_suffix(handle, 0, ".state", O_RDONLY),
        rust_open_suffix(&mut dirs, Slot::Base, ".state", O_RDONLY)
    );

    // O_RDWR | O_CREAT creates a missing file on both sides.
    let written = b"STATE";
    let mut writer = dirs
        .open_suffix_slot(Slot::Base, ".state", O_RDWR | O_CREAT)
        .expect("Rust creates state file");
    assert_eq!(writer.write(written), written.len() as isize);
    writer.close();
    assert_eq!(
        oracle_write_suffix(handle, 0, ".state", O_RDWR | O_CREAT, written),
        written.len() as i32
    );
    assert_eq!(
        fs::read(temp.join("game.state")).expect("read state"),
        written
    );

    assert_eq!(
        oracle_write_suffix(handle, 0, ".cfg", O_RDWR | O_CREAT, b"CONFIG"),
        6
    );
    let mut writer = dirs
        .open_suffix_slot(Slot::Base, ".cfg", O_RDWR | O_CREAT)
        .expect("Rust opens config file");
    assert_eq!(writer.write(b"CONFIG"), 6);
    writer.close();
    assert_eq!(
        fs::read(temp.join("game.cfg")).expect("read config"),
        b"CONFIG"
    );
    for suffix in [".state", ".cfg"] {
        assert_eq!(
            oracle_open_suffix(handle, 0, suffix, O_RDONLY),
            rust_open_suffix(&mut dirs, Slot::Base, suffix, O_RDONLY)
        );
    }

    unsafe { oracle_dirs_detach_base(handle) };
    dirs.detach_base();
    assert_states(handle, &dirs);
    for (_, slot) in SLOTS {
        assert_eq!(dirs.slot_state(slot), SlotState::Absent);
    }
    assert_eq!(oracle_base_name(handle), dirs.base_name());

    unsafe { oracle_dirs_detach_base(handle) };
    dirs.detach_base();
    assert_states(handle, &dirs);

    oracle_close(handle);
}

#[test]
fn filter_matches_oracle() {
    let temp = TempDir::new("filter");
    fs::write(temp.join("tiny.gba"), b"T").expect("write tiny");
    fs::write(temp.join("large.gba"), b"LARGEFILE").expect("write large");
    let tiny = temp.join("tiny.gba");
    let large = temp.join("large.gba");

    let handle = unsafe { oracle_dirs_new() };
    let mut dirs = DirectorySet::new();

    let mut reject = |file: &mut dyn VFile| file.size() > 3;
    assert!(dirs.open_path(&forward(&tiny), Some(&mut reject)).is_none());
    assert_eq!(oracle_open_path(handle, &tiny, 2), None);
    assert_eq!(oracle_dirs_slot_state_code(handle, 0), -1);
    assert_eq!(dirs.slot_state(Slot::Base), SlotState::Absent);

    assert_eq!(
        oracle_open_path(handle, &large, 2),
        Some(b"LARGEFILE".to_vec())
    );
    let mut accept = |file: &mut dyn VFile| file.size() > 3;
    let mut file = dirs
        .open_path(&forward(&large), Some(&mut accept))
        .expect("large file accepted");
    assert_eq!(file.read_to_end(), b"LARGEFILE");
    file.close();
    assert_eq!(oracle_base_name(handle), dirs.base_name());
    assert_states(handle, &dirs);

    // A rejected file must not disturb the existing base.
    assert_eq!(oracle_open_path(handle, &tiny, 2), None);
    let mut reject = |file: &mut dyn VFile| file.size() > 3;
    assert!(dirs.open_path(&forward(&tiny), Some(&mut reject)).is_none());
    assert_eq!(oracle_base_name(handle), dirs.base_name());
    assert_states(handle, &dirs);

    oracle_close(handle);
}

fn oracle_dirs_slot_state_code(handle: *mut c_void, slot: i32) -> i32 {
    unsafe { oracle_dirs_slot_state(handle, slot) }
}

#[test]
fn attach_and_detach_base_match_oracle() {
    let temp = TempDir::new("attach");
    fs::create_dir_all(temp.join("base")).expect("create base");
    fs::write(temp.join("base/marker"), b"BASE").expect("write marker");
    let base = temp.join("base");

    let handle = unsafe { oracle_dirs_new() };
    let mut dirs = DirectorySet::new();

    assert_eq!(
        unsafe { oracle_dirs_attach_base(handle, c_path(&base).as_ptr()) },
        1
    );
    dirs.attach_base(Some(Box::new(DiskDir::open(&base).expect("open base"))));
    assert_states(handle, &dirs);
    for slot in [
        Slot::Save,
        Slot::Patch,
        Slot::State,
        Slot::Screenshot,
        Slot::Cheats,
    ] {
        assert_eq!(dirs.slot_state(slot), SlotState::Base);
    }
    assert_eq!(
        oracle_open_in(handle, 2, "marker", O_RDONLY),
        rust_open_in(&mut dirs, Slot::Save, "marker", O_RDONLY)
    );

    unsafe { oracle_dirs_detach_base(handle) };
    dirs.detach_base();
    assert_states(handle, &dirs);
    for (_, slot) in SLOTS {
        assert_eq!(dirs.slot_state(slot), SlotState::Absent);
    }

    // Attaching a new base fills the managed slots again.
    unsafe { oracle_dirs_attach_base(handle, c_path(&base).as_ptr()) };
    dirs.attach_base(Some(Box::new(DiskDir::open(&base).expect("reopen base"))));
    assert_states(handle, &dirs);

    unsafe { oracle_dirs_deinit(handle) };
    dirs.deinit();
    assert_states(handle, &dirs);

    oracle_close(handle);
}

fn config_dir() -> PathBuf {
    std::env::current_exe()
        .expect("current exe")
        .parent()
        .expect("exe parent")
        .to_path_buf()
}

fn remove_dir_quiet(path: &Path) {
    let _ = fs::remove_dir_all(path);
}

#[test]
fn map_options_match_oracle() {
    let exe_dir = config_dir();
    let ini = exe_dir.join("portable.ini");
    let created_ini = !ini.exists();
    fs::write(&ini, b"").expect("write portable.ini");

    let id = format!(
        "{}-{}",
        process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let rel_save = format!("dirs-test-save-{id}");
    let rel_state = format!("dirs-test-state-{id}");
    let rel_patch = format!("dirs-test-patch-{id}");
    let rel_created = [&rel_save, &rel_state, &rel_patch].map(|name| exe_dir.join(name));

    let temp = TempDir::new("map");
    let shot = temp.join("shots");
    let cheats = temp.join("cheats");
    let save2 = temp.join("save2");
    fs::create_dir_all(&shot).expect("create shots");
    fs::create_dir_all(&cheats).expect("create cheats");
    fs::create_dir_all(&save2).expect("create save2");

    let options = CoreOptions {
        savegame_path: Some(rel_save.clone()),
        savestate_path: Some(rel_state.clone()),
        screenshot_path: Some(forward(&shot)),
        patch_path: Some(rel_patch.clone()),
        cheats_path: Some(forward(&cheats)),
    };

    let handle = unsafe { oracle_dirs_new() };
    let mut dirs = DirectorySet::new();

    let savegame = c_text(options.savegame_path.as_ref().expect("save path"));
    let savestate = c_text(options.savestate_path.as_ref().expect("state path"));
    let screenshot = c_text(options.screenshot_path.as_ref().expect("shot path"));
    let patch = c_text(options.patch_path.as_ref().expect("patch path"));
    let cheats_c = c_text(options.cheats_path.as_ref().expect("cheats path"));
    unsafe {
        oracle_dirs_map_options(
            handle,
            savegame.as_ptr(),
            savestate.as_ptr(),
            screenshot.as_ptr(),
            patch.as_ptr(),
            cheats_c.as_ptr(),
        )
    };
    dirs.map_options(&options);

    assert_states(handle, &dirs);
    for slot in [
        Slot::Save,
        Slot::State,
        Slot::Screenshot,
        Slot::Patch,
        Slot::Cheats,
    ] {
        assert_eq!(dirs.slot_state(slot), SlotState::Present);
    }
    for path in &rel_created {
        assert!(path.is_dir(), "{} should have been created", path.display());
    }
    for (name, dir) in [
        ("save-marker", exe_dir.join(&rel_save)),
        ("state-marker", exe_dir.join(&rel_state)),
        ("shot-marker", shot.clone()),
        ("patch-marker", exe_dir.join(&rel_patch)),
        ("cheat-marker", cheats.clone()),
    ] {
        fs::write(dir.join(name), name.as_bytes()).expect("write marker");
    }
    for slot in [
        Slot::Save,
        Slot::State,
        Slot::Screenshot,
        Slot::Patch,
        Slot::Cheats,
    ] {
        let name = match slot {
            Slot::Save => "save-marker",
            Slot::State => "state-marker",
            Slot::Screenshot => "shot-marker",
            Slot::Patch => "patch-marker",
            _ => "cheat-marker",
        };
        let code = SLOTS
            .iter()
            .find(|(_, candidate)| *candidate == slot)
            .map(|(code, _)| *code)
            .expect("slot code");
        assert_eq!(
            oracle_open_in(handle, code, name, O_RDONLY),
            rust_open_in(&mut dirs, slot, name, O_RDONLY)
        );
    }

    // Attaching a base leaves independently owned directories in place.
    fs::create_dir_all(temp.join("base")).expect("create base");
    let base = temp.join("base");
    unsafe { oracle_dirs_attach_base(handle, c_path(&base).as_ptr()) };
    dirs.attach_base(Some(Box::new(DiskDir::open(&base).expect("open base"))));
    assert_states(handle, &dirs);
    assert_eq!(dirs.slot_state(Slot::Save), SlotState::Present);

    // Replacing the save directory closes the old handle and keeps the new one distinct.
    fs::write(save2.join("second"), b"SECOND").expect("write second");
    let replace = CoreOptions {
        savegame_path: Some(forward(&save2)),
        ..CoreOptions::default()
    };
    let replace_path = c_text(replace.savegame_path.as_ref().expect("replacement"));
    unsafe {
        oracle_dirs_map_options(
            handle,
            replace_path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    dirs.map_options(&replace);
    assert_states(handle, &dirs);
    assert_eq!(dirs.slot_state(Slot::Save), SlotState::Present);
    assert_eq!(
        oracle_open_in(handle, 2, "second", O_RDONLY),
        rust_open_in(&mut dirs, Slot::Save, "second", O_RDONLY)
    );

    // Null option fields preserve the existing mapping.
    dirs.map_options(&CoreOptions::default());
    assert_states(handle, &dirs);

    unsafe { oracle_dirs_detach_base(handle) };
    dirs.detach_base();
    assert_states(handle, &dirs);
    assert_eq!(dirs.slot_state(Slot::Save), SlotState::Present);
    assert_eq!(dirs.slot_state(Slot::State), SlotState::Present);

    unsafe { oracle_dirs_deinit(handle) };
    dirs.deinit();
    assert_states(handle, &dirs);
    for (_, slot) in SLOTS {
        assert_eq!(dirs.slot_state(slot), SlotState::Absent);
    }

    oracle_close(handle);
    for path in &rel_created {
        remove_dir_quiet(path);
    }
    remove_dir_quiet(&shot);
    remove_dir_quiet(&cheats);
    remove_dir_quiet(&save2);
    if created_ini {
        let _ = fs::remove_file(ini);
    }
}

#[test]
fn disk_dir_lists_rewinds_and_deletes() {
    let temp = TempDir::new("disk");
    fs::write(temp.join("a"), b"a").expect("write a");
    fs::write(temp.join("b"), b"bb").expect("write b");
    fs::create_dir_all(temp.join("sub")).expect("create sub");

    let mut dir = DiskDir::open(&temp.path).expect("open temp");
    let mut names: Vec<String> = Vec::new();
    while let Some(entry) = dir.list_next() {
        match entry.kind {
            VfsType::File => names.push(entry.name),
            VfsType::Directory => names.push(format!("{}/", entry.name)),
        }
    }
    names.sort();
    assert_eq!(names, ["a", "b", "sub/"]);

    dir.rewind();
    let mut again = Vec::new();
    while let Some(entry) = dir.list_next() {
        again.push(entry.name);
    }
    again.sort();
    assert_eq!(again, ["a", "b", "sub"]);

    let mut child = dir.open_dir("sub").expect("open subdirectory");
    assert!(child.list_next().is_none());
    child.close();

    assert!(dir.delete_file("a"));
    assert!(!dir.delete_file("missing"));
    assert!(dir.delete_file("sub"));
    assert!(!temp.join("a").exists());
    assert!(!temp.join("sub").exists());
}

#[test]
fn disk_file_modes_follow_vfile() {
    let temp = TempDir::new("modes");
    let path = temp.join("new.bin");
    assert!(DiskFile::open(&path, O_RDONLY).is_none());

    let mut file = DiskFile::open(&path, O_RDWR).expect("O_RDWR creates");
    assert_eq!(file.write(b"data"), 4);
    assert!(file.close());
    assert_eq!(fs::read(&path).expect("read file"), b"data");

    let mut file = DiskFile::open(&path, O_RDONLY).expect("read");
    assert_eq!(file.read_to_end(), b"data");
    assert_eq!(file.size(), 4);
    assert!(file.close());
}

struct ArchiveFile(&'static [u8]);

impl VFile for ArchiveFile {
    fn read(&mut self, buffer: &mut [u8]) -> isize {
        let count = buffer.len().min(self.0.len());
        buffer[..count].copy_from_slice(&self.0[..count]);
        self.0 = &self.0[count..];
        count as isize
    }

    fn write(&mut self, _buffer: &[u8]) -> isize {
        -1
    }

    fn size(&mut self) -> i64 {
        self.0.len() as i64
    }

    fn close(&mut self) -> bool {
        true
    }
}

struct ArchiveDir {
    entries: Vec<DirEntry>,
    index: usize,
}

impl ArchiveDir {
    fn new() -> Self {
        Self {
            entries: vec![
                DirEntry {
                    name: "rom.gba".to_string(),
                    kind: VfsType::File,
                },
                DirEntry {
                    name: "sub".to_string(),
                    kind: VfsType::Directory,
                },
            ],
            index: 0,
        }
    }
}

impl VDir for ArchiveDir {
    fn close(&mut self) -> bool {
        true
    }

    fn rewind(&mut self) {
        self.index = 0;
    }

    fn list_next(&mut self) -> Option<DirEntry> {
        let entry = self.entries.get(self.index).cloned()?;
        self.index += 1;
        Some(entry)
    }

    fn open_file(&mut self, name: &str, _mode: i32) -> Option<Box<dyn VFile>> {
        (name == "rom.gba").then(|| Box::new(ArchiveFile(b"ARCHIVED")) as Box<dyn VFile>)
    }

    fn open_dir(&mut self, _name: &str) -> Option<Box<dyn VDir>> {
        None
    }

    fn delete_file(&mut self, _name: &str) -> bool {
        false
    }
}

#[test]
fn archive_fallback_mounts_before_disk() {
    let mut dirs = DirectorySet::new();
    dirs.set_archive_opener(|_path| Some(Box::new(ArchiveDir::new())));
    let mut file = dirs
        .open_path("/no/such/game.zip", None)
        .expect("archive provides the file");
    assert_eq!(file.read_to_end(), b"ARCHIVED");
    file.close();
    assert_eq!(dirs.slot_state(Slot::Archive), SlotState::Present);

    // An archive whose files are all rejected is closed and reports nothing.
    let mut rejected = |file: &mut dyn VFile| {
        let _ = file.size();
        false
    };
    assert!(
        dirs.open_path("/no/such/other.zip", Some(&mut rejected))
            .is_none()
    );
    assert_eq!(dirs.slot_state(Slot::Archive), SlotState::Present);

    // Once an archive opens, C never falls back to the plain file even when every entry is
    // rejected.
    let temp = TempDir::new("archive");
    let disk_file = temp.join("still-on-disk.zip");
    fs::write(&disk_file, b"DISK").expect("write fake archive");
    let mut rejected = |file: &mut dyn VFile| {
        let _ = file.size();
        false
    };
    assert!(
        dirs.open_path(&forward(&disk_file), Some(&mut rejected))
            .is_none()
    );
    assert_eq!(dirs.base_name(), "game");
}
