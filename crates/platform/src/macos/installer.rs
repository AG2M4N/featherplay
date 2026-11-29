//! The app bundle this copy runs from, and putting a newer one in its place: the update in
//! place (`supports(Feature::InPlaceUpdate)`), for a copy that runs from a `featherplay.app`
//! in a folder this user may write (`/Applications` for an administrator, `~/Applications`).
//!
//! The release's zip, once the updater has checked it against the signed checksums, is
//! unpacked beside the bundle (`stage_bundle`: same volume, so the swap is two renames) and
//! its bundle checked: featherplay's bundle id, its program, a code signature that verifies.
//! Once featherplay has quit, a shell started for it (`start_setup` with `swap_command`)
//! moves the old bundle aside, the new one in, deletes the old one and opens the new one; a
//! failed move puts the old bundle back.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

/// Waits for the process `$1` to end, a tenth of a second at a time and 30 s at most, then
/// runs the rest of its arguments. A program that outlives the wait starts anyway, and then
/// finds the old copy still running (`instance`).
const WAIT_THEN_RUN: &str = r#"pid=$1; shift; n=0
while kill -0 "$pid" 2>/dev/null && [ "$n" -lt 300 ]; do sleep 0.1; n=$((n + 1)); done
exec "$@""#;

/// The bundle id every featherplay bundle has (`APP_ID`, `packaging/macos/build-app.sh`).
const BUNDLE_ID: &str = crate::APP_ID;

/// The `featherplay.app` this process runs from, if it can be replaced: its program is
/// `<bundle>/Contents/MacOS/featherplay`, and this user may write the folder it's in. A
/// binary run from a build folder, or a bundle in a folder this user can't write, doesn't
/// count, and is only told about a newer version.
pub fn app_bundle() -> Option<std::path::PathBuf> {
    let exe = fs::canonicalize(std::env::current_exe().ok()?).ok()?;
    bundle_of(&exe).filter(|b| b.parent().is_some_and(writable))
}

/// The bundle a program at `exe` is the main program of.
fn bundle_of(exe: &Path) -> Option<std::path::PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    let named = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && bundle.extension()? == "app";
    named.then(|| bundle.to_path_buf())
}

/// Whether this user may create files in `dir`.
fn writable(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is a NUL-terminated string that lives across the call.
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

/// Unpacks the release's `zip` (one `featherplay.app` at its top, as `build-app.sh` makes it)
/// into a new folder beside `bundle`, and checks what came out: a bundle with featherplay's
/// id and program whose code signature verifies. The new bundle's path; on any failure the
/// folder is gone again.
pub fn stage_bundle(zip: &Path, bundle: &Path) -> io::Result<std::path::PathBuf> {
    let dir = bundle
        .parent()
        .ok_or_else(|| io::Error::other("the bundle has no folder"))?
        .join(format!(".featherplay-update-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir(&dir)?;
    let staged = (|| {
        run(Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(zip)
            .arg(&dir))?;
        let new = dir.join("featherplay.app");
        check_bundle(&new)?;
        Ok(new)
    })();
    if staged.is_err() {
        let _ = fs::remove_dir_all(&dir);
    }
    staged
}

/// Whether `bundle` is a featherplay: its `Info.plist` names featherplay's bundle id and
/// program, the program is there and runs, and its code signature verifies.
fn check_bundle(bundle: &Path) -> io::Result<()> {
    let wrong = |what: &str| io::Error::other(format!("the update's bundle: {what}"));
    let plist = bundle.join("Contents/Info.plist");
    let read = |key: &str| -> io::Result<String> {
        let out = Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(&plist)
            .stderr(Stdio::null())
            .output()?;
        if !out.status.success() {
            return Err(wrong(&format!("no {key}")));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    if read("CFBundleIdentifier")? != BUNDLE_ID {
        return Err(wrong("another app's bundle id"));
    }
    if read("CFBundleExecutable")? != "featherplay" {
        return Err(wrong("another program"));
    }
    let exe = bundle.join("Contents/MacOS/featherplay");
    let runs = fs::metadata(&exe).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if !runs {
        return Err(wrong("no program"));
    }
    run(Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict"])
        .arg(bundle))
    .map_err(|_| wrong("its code signature doesn't verify"))
}

/// Runs `command` to its end, quietly; an error unless it succeeded.
fn run(command: &mut Command) -> io::Result<()> {
    let status = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("{command:?} ended with {status}")))
    }
}

/// Swaps `staged` (from `stage_bundle`) in for `bundle` and opens it: for `start_setup`, so it
/// runs once featherplay has quit. The old bundle is moved aside first and put back if the
/// new one can't be moved in; the staging folder and the old bundle are deleted after.
const SWAP: &str = r#"bundle=$1; staged=$2; opener=$3; old="$bundle.old-$$"
mv "$bundle" "$old" || exit 1
if mv "$staged" "$bundle"; then
    rm -rf "$old" "$(dirname "$staged")"
else
    mv "$old" "$bundle"
fi
exec "$opener" "$bundle""#;

/// The command that swaps `staged` in for `bundle` and opens it (`SWAP`).
pub fn swap_command(bundle: &Path, staged: &Path) -> Command {
    swap_then(bundle, staged, Path::new("/usr/bin/open"))
}

/// `swap_command`, running `opener` on the bundle at the end.
fn swap_then(bundle: &Path, staged: &Path, opener: &Path) -> Command {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(SWAP)
        .arg("featherplay-update")
        .arg(bundle)
        .arg(staged)
        .arg(opener);
    command
}

/// Replaces `target` with what `write` writes, all at once: into a new file beside it, which
/// is flushed to the disk, given `target`'s permissions (executable for its owner at
/// least) and renamed over it. If `write` fails, or anything after it, `target` is as it was
/// and the new file is gone.
pub fn replace_file(
    target: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a file path",
        ));
    };
    let mode = fs::metadata(target).map_or(0o755, |m| m.permissions().mode() & 0o7777) | 0o100;
    let mut part_name = OsStr::new(".").to_os_string();
    part_name.push(name);
    part_name.push(".update");
    let part = dir.join(part_name);
    let _ = fs::remove_file(&part);
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .open(&part)?;
        write(&mut file)?;
        file.sync_all()?;
        fs::set_permissions(&part, Permissions::from_mode(mode))?;
        fs::rename(&part, target)?;
        // The rename itself, on the disk.
        File::open(dir)?.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

/// Starts the program `command()` names, with its arguments and environment, once this
/// process has ended (`WAIT_THEN_RUN`), so that it doesn't find this copy still running. It
/// runs in a process group of its own, which outlives this one and the terminal it was
/// started from.
pub fn start_setup(command: impl Fn() -> Command) -> io::Result<()> {
    start_after(std::process::id(), &command())
}

fn start_after(pid: u32, command: &Command) -> io::Result<()> {
    let mut sh = Command::new("/bin/sh");
    sh.arg("-c")
        .arg(WAIT_THEN_RUN)
        .arg("featherplay-restart")
        .arg(pid.to_string())
        .arg(command.get_program())
        .args(command.get_args());
    for (key, value) in command.get_envs() {
        match value {
            Some(value) => sh.env(key, value),
            None => sh.env_remove(key),
        };
    }
    sh.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let base = std::env::var_os("FEATHERPLAY_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base
            .join("test-installer")
            .join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_replaced_file_has_the_new_bytes_and_stays_executable() {
        let dir = scratch("replace");
        let target = dir.join("featherplay-x86_64.AppImage");
        fs::write(&target, b"old").unwrap();
        fs::set_permissions(&target, Permissions::from_mode(0o750)).unwrap();

        replace_file(&target, |f| f.write_all(b"new")).unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"new");
        let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o750);
        assert_eq!(names(&dir), ["featherplay-x86_64.AppImage"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_write_leaves_the_old_file_and_no_other() {
        let dir = scratch("replace-fails");
        let target = dir.join("featherplay-x86_64.AppImage");
        fs::write(&target, b"old").unwrap();
        fs::set_permissions(&target, Permissions::from_mode(0o644)).unwrap();

        let err = replace_file(&target, |f| {
            f.write_all(b"half")?;
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "sha256 mismatch",
            ))
        })
        .unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert_eq!(names(&dir), ["featherplay-x86_64.AppImage"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_a_bundles_own_program_is_in_a_bundle() {
        let exe = Path::new("/Applications/featherplay.app/Contents/MacOS/featherplay");
        assert_eq!(
            bundle_of(exe).as_deref(),
            Some(Path::new("/Applications/featherplay.app"))
        );
        assert_eq!(
            bundle_of(Path::new("/repo/target/release/featherplay")),
            None
        );
        assert_eq!(
            bundle_of(Path::new("/x/featherplay/Contents/MacOS/featherplay")),
            None
        );
        // The test program isn't in a bundle.
        assert_eq!(app_bundle(), None);
    }

    /// A bundle made as build-app.sh makes one (signed ad hoc), zipped as ditto zips it, is
    /// staged beside the installed one, swapped in for it, and the old one is gone; a zip with
    /// another app's bundle is refused, and leaves nothing behind.
    #[test]
    fn a_release_zip_is_staged_checked_and_swapped_in() {
        let dir = scratch("bundle-update");
        let make = |at: &Path, id: &str, marker: &str| {
            fs::create_dir_all(at.join("Contents/MacOS")).unwrap();
            fs::write(
                at.join("Contents/Info.plist"),
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
                     <key>CFBundleIdentifier</key><string>{id}</string>\
                     <key>CFBundleExecutable</key><string>featherplay</string>\
                     <key>CFBundlePackageType</key><string>APPL</string></dict></plist>"
                ),
            )
            .unwrap();
            let exe = at.join("Contents/MacOS/featherplay");
            fs::copy("/usr/bin/true", &exe).unwrap();
            fs::create_dir_all(at.join("Contents/Resources")).unwrap();
            fs::write(at.join("Contents/Resources/marker"), marker).unwrap();
            run(Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-"])
                .arg(at))
            .unwrap();
        };
        let zip_of = |bundle: &Path, zip: &Path| {
            run(Command::new("/usr/bin/ditto")
                .args(["-c", "-k", "--keepParent"])
                .arg(bundle)
                .arg(zip))
            .unwrap();
        };
        let installed = dir.join("Applications/featherplay.app");
        make(&installed, BUNDLE_ID, "old");
        let release = dir.join("release/featherplay.app");
        make(&release, BUNDLE_ID, "new");
        let zip = dir.join("featherplay-macos-arm64.zip");
        zip_of(&release, &zip);

        let staged = stage_bundle(&zip, &installed).unwrap();
        assert!(staged.starts_with(dir.join("Applications")));
        // `true` for `open`: the stand-in isn't opened.
        let status = swap_then(&installed, &staged, Path::new("/usr/bin/true"))
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(
            fs::read_to_string(installed.join("Contents/Resources/marker")).unwrap(),
            "new"
        );
        let left: Vec<_> = fs::read_dir(dir.join("Applications"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            left,
            ["featherplay.app"],
            "the old bundle and the staging folder are gone"
        );

        let other = dir.join("other/featherplay.app");
        make(&other, "com.example.other", "x");
        let bad = dir.join("other.zip");
        zip_of(&other, &bad);
        assert!(stage_bundle(&bad, &installed).is_err());
        let left = fs::read_dir(dir.join("Applications")).unwrap().count();
        assert_eq!(left, 1, "a refused update leaves nothing");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_program_starts_once_the_process_has_ended() {
        let dir = scratch("start-after");
        let mark = dir.join("started");
        let mut waited = Command::new("sleep").arg("30").spawn().unwrap();
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(r#"printf '%s' "$MARK_TEXT" > "$1""#)
            .arg("sh")
            .arg(&mark)
            .env("MARK_TEXT", "after");

        start_after(waited.id(), &command).unwrap();

        std::thread::sleep(Duration::from_millis(300));
        assert!(!mark.exists(), "started before the process ended");
        // Ended and reaped, so `kill -0` no longer finds it.
        waited.kill().unwrap();
        waited.wait().unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while !mark.exists() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(fs::read_to_string(&mark).unwrap(), "after");
        fs::remove_dir_all(&dir).unwrap();
    }
}
