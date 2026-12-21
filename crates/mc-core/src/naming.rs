//! Output file naming, collision suffixes, subtitle sidecar names and temp file names.

use crate::paths::{name_key, FsOps};
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// Layout of an output name relative to the source stem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputNaming {
    /// `<stem>.<ext>`, collisions add ` (N)` before the extension.
    Regular,
    /// `<stem> (audio <track>).<ext>`, collisions add ` (N)` after ` (audio N)`.
    /// `track` is the 1-based display number among audio streams.
    AudioTrack(u32),
}

/// File stem (name without the last extension).
pub fn stem_of(path: &Path) -> OsString {
    path.file_stem().map(|s| s.to_os_string()).unwrap_or_default()
}

/// File name of a path as display string.
pub fn file_name_string(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn push_stem_suffix(stem: &OsStr, suffix: &str, ext: &str) -> OsString {
    let mut s = stem.to_os_string();
    s.push(suffix);
    s.push(".");
    s.push(ext);
    s
}

/// `stem.ext` (collision 0) or `stem (N).ext` (collision N >= 1).
pub fn numbered_name(stem: &OsStr, ext: &str, collision: u32) -> OsString {
    if collision == 0 {
        push_stem_suffix(stem, "", ext)
    } else {
        push_stem_suffix(stem, &format!(" ({collision})"), ext)
    }
}

/// Base stem for an audio track output: `stem (audio N)`.
pub fn audio_track_stem(stem: &OsStr, track_no: u32) -> OsString {
    let mut s = stem.to_os_string();
    s.push(format!(" (audio {track_no})"));
    s
}

/// Output file name for a naming layout with a collision index.
pub fn output_name(stem: &OsStr, naming: OutputNaming, ext: &str, collision: u32) -> OsString {
    match naming {
        OutputNaming::Regular => numbered_name(stem, ext, collision),
        OutputNaming::AudioTrack(n) => numbered_name(&audio_track_stem(stem, n), ext, collision),
    }
}

/// Subtitle sidecar name derived from the final MP4 file stem:
/// `clip-subtitles.txt`, collision -> `clip-subtitles (1).txt`.
pub fn subtitle_name(mp4_stem: &OsStr, collision: u32) -> OsString {
    let mut base = mp4_stem.to_os_string();
    base.push("-subtitles");
    numbered_name(&base, "txt", collision)
}

/// Unique temporary file name in the destination folder: `.mediaconverter-<uuid>.part`.
pub fn temp_name() -> OsString {
    OsString::from(format!(".mediaconverter-{}.part", uuid::Uuid::new_v4()))
}

/// First free output path for the given naming (no reservations, checks `fs`).
pub fn find_free_output(dir: &Path, stem: &OsStr, naming: OutputNaming, ext: &str, fs: &dyn FsOps) -> PathBuf {
    let mut n = 0u32;
    loop {
        let candidate = dir.join(output_name(stem, naming, ext, n));
        if !fs.exists(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// First free sidecar path for a final MP4 path (checks `fs`).
pub fn find_free_subtitle(mp4_final: &Path, fs: &dyn FsOps) -> PathBuf {
    let dir = mp4_final.parent().unwrap_or_else(|| Path::new(""));
    let stem = stem_of(mp4_final);
    let mut n = 0u32;
    loop {
        let candidate = dir.join(subtitle_name(&stem, n));
        if !fs.exists(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Tracks names already handed out during planning so that a preview matches what the
/// sequential queue will produce (on top of files that already exist on disk).
#[derive(Default)]
pub struct NameReservations {
    taken: HashSet<String>,
}

impl NameReservations {
    pub fn new() -> Self {
        Self::default()
    }

    fn taken(&self, path: &Path, fs: &dyn FsOps) -> bool {
        self.taken.contains(&name_key(path.as_os_str())) || fs.exists(path)
    }

    fn mark(&mut self, path: &Path) {
        self.taken.insert(name_key(path.as_os_str()));
    }

    pub fn reserve_output(&mut self, dir: &Path, stem: &OsStr, naming: OutputNaming, ext: &str, fs: &dyn FsOps) -> PathBuf {
        let mut n = 0u32;
        loop {
            let candidate = dir.join(output_name(stem, naming, ext, n));
            if !self.taken(&candidate, fs) {
                self.mark(&candidate);
                return candidate;
            }
            n += 1;
        }
    }

    pub fn reserve_subtitle(&mut self, mp4_final: &Path, fs: &dyn FsOps) -> PathBuf {
        let dir = mp4_final.parent().unwrap_or_else(|| Path::new(""));
        let stem = stem_of(mp4_final);
        let mut n = 0u32;
        loop {
            let candidate = dir.join(subtitle_name(&stem, n));
            if !self.taken(&candidate, fs) {
                self.mark(&candidate);
                return candidate;
            }
            n += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::{MemFs, RenameOutcome};
    use std::io;

    #[test]
    fn regular_names_and_collisions() {
        let stem = OsStr::new("photo");
        assert_eq!(numbered_name(stem, "jpg", 0), OsString::from("photo.jpg"));
        assert_eq!(numbered_name(stem, "jpg", 1), OsString::from("photo (1).jpg"));
        assert_eq!(numbered_name(stem, "jpg", 2), OsString::from("photo (2).jpg"));
    }

    #[test]
    fn audio_track_names_and_collisions() {
        let stem = OsStr::new("clip");
        assert_eq!(audio_track_stem(stem, 1), OsString::from("clip (audio 1)"));
        assert_eq!(output_name(stem, OutputNaming::AudioTrack(1), "mp3", 0), OsString::from("clip (audio 1).mp3"));
        assert_eq!(output_name(stem, OutputNaming::AudioTrack(1), "mp3", 1), OsString::from("clip (audio 1) (1).mp3"));
        assert_eq!(output_name(stem, OutputNaming::AudioTrack(2), "mp3", 0), OsString::from("clip (audio 2).mp3"));
    }

    #[test]
    fn subtitle_names() {
        let stem = OsStr::new("clip");
        assert_eq!(subtitle_name(stem, 0), OsString::from("clip-subtitles.txt"));
        assert_eq!(subtitle_name(stem, 1), OsString::from("clip-subtitles (1).txt"));
        let collided = OsStr::new("clip (1)");
        assert_eq!(subtitle_name(collided, 0), OsString::from("clip (1)-subtitles.txt"));
        assert_eq!(subtitle_name(collided, 1), OsString::from("clip (1)-subtitles (1).txt"));
    }

    #[test]
    fn temp_names_are_unique_and_match_pattern() {
        let a = temp_name();
        let b = temp_name();
        assert_ne!(a, b);
        let s = a.to_string_lossy();
        assert!(s.starts_with(".mediaconverter-"));
        assert!(s.ends_with(".part"));
    }

    #[test]
    fn stem_handles_dots_and_unicode() {
        assert_eq!(stem_of(Path::new(r"C:\d\my.clip.final.mp4")), OsString::from("my.clip.final"));
        assert_eq!(stem_of(Path::new(r"C:\d\фото.png")), OsString::from("фото"));
        assert_eq!(file_name_string(Path::new(r"C:\d\фото.png")), "фото.png");
    }

    #[test]
    fn free_output_skips_existing_files_and_directories_case_insensitively() {
        let fs = MemFs::new();
        fs.add_file(r"C:\d\photo.jpg");
        fs.add_dir(r"C:\D\PHOTO (1).JPG"); // occupied by a directory, different case
        let got = find_free_output(Path::new(r"C:\d"), OsStr::new("photo"), OutputNaming::Regular, "jpg", &fs);
        assert_eq!(got, PathBuf::from(r"C:\d\photo (2).jpg"));
    }

    #[test]
    fn free_subtitle_skips_existing() {
        let fs = MemFs::new();
        fs.add_file(r"C:\d\clip-subtitles.txt");
        fs.add_file(r"C:\d\clip-subtitles (1).txt");
        let got = find_free_subtitle(Path::new(r"C:\d\clip.mp4"), &fs);
        assert_eq!(got, PathBuf::from(r"C:\d\clip-subtitles (2).txt"));
    }

    #[test]
    fn reservations_simulate_sequential_batch() {
        let fs = MemFs::new();
        fs.add_file(r"C:\d\clip.mkv");
        let mut r = NameReservations::new();
        let a = r.reserve_output(Path::new(r"C:\d"), OsStr::new("clip"), OutputNaming::Regular, "mkv", &fs);
        let b = r.reserve_output(Path::new(r"C:\d"), OsStr::new("clip"), OutputNaming::Regular, "mkv", &fs);
        let c = r.reserve_output(Path::new(r"C:\d"), OsStr::new("clip"), OutputNaming::Regular, "mkv", &fs);
        assert_eq!(a, PathBuf::from(r"C:\d\clip (1).mkv"));
        assert_eq!(b, PathBuf::from(r"C:\d\clip (2).mkv"));
        assert_eq!(c, PathBuf::from(r"C:\d\clip (3).mkv"));
        // Sidecar reservations follow the MP4 final name.
        let s1 = r.reserve_subtitle(&a, &fs);
        let s2 = r.reserve_subtitle(&a, &fs);
        assert_eq!(s1, PathBuf::from(r"C:\d\clip (1)-subtitles.txt"));
        assert_eq!(s2, PathBuf::from(r"C:\d\clip (1)-subtitles (1).txt"));
    }

    #[test]
    fn rename_race_outcome_is_observable() {
        // Sanity check of the FsOps contract used by the queue retry loop.
        struct RaceFs;
        impl FsOps for RaceFs {
            fn exists(&self, _: &Path) -> bool { false }
            fn is_dir(&self, _: &Path) -> bool { false }
            fn rename_noreplace(&self, _: &Path, _: &Path) -> io::Result<RenameOutcome> { Ok(RenameOutcome::AlreadyExists) }
            fn remove_file(&self, _: &Path) -> io::Result<()> { Ok(()) }
            fn atomic_write_replace(&self, _: &Path, _: &[u8]) -> io::Result<()> { Ok(()) }
            fn write_file(&self, _: &Path, _: &[u8]) -> io::Result<()> { Ok(()) }
            fn create_dir_all(&self, _: &Path) -> io::Result<()> { Ok(()) }
        }
        assert_eq!(RaceFs.rename_noreplace(Path::new("a"), Path::new("b")).unwrap(), RenameOutcome::AlreadyExists);
    }
}
