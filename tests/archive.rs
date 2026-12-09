use secure_zip::archive::{Progress, create_archive};
use sevenz_rust2::{ArchiveReader, Password};
use std::{
    fs::{self, File},
    path::PathBuf,
    sync::atomic::Ordering,
};
use tempfile::tempdir;

#[test]
fn every_file_is_encrypted_and_round_trips_including_empty_and_unicode() {
    let dir = tempdir().unwrap();
    let samples: Vec<(&str, Vec<u8>)> = vec![
        ("notes.txt", b"Private notes\n".repeat(4096)),
        ("empty.txt", vec![]),
        (
            "résumé-日本語.bin",
            (0..=255).cycle().take(600_000).collect(),
        ),
    ];
    let paths: Vec<_> = samples
        .iter()
        .map(|(name, contents)| {
            let path = dir.path().join(name);
            fs::write(&path, contents).unwrap();
            path
        })
        .collect();
    let output = dir.path().join("encrypted.7z");
    let progress = Progress::default();
    let password = "Test-only long password 🔒";
    create_archive(&paths, &output, password, &progress).unwrap();
    // An incorrect or missing password must fail before any names can be read.
    for password in [Password::empty(), "wrong password".into()] {
        assert!(ArchiveReader::new(File::open(&output).unwrap(), password).is_err());
    }
    let mut archive = ArchiveReader::new(File::open(&output).unwrap(), password.into()).unwrap();
    assert_eq!(archive.archive().files.len(), samples.len());
    let mut visited = 0;
    archive
        .for_each_entries(|entry, reader| {
            let (name, contents) = &samples[visited];
            assert_eq!(entry.name(), *name);
            let mut decoded = Vec::new();
            reader.read_to_end(&mut decoded).unwrap();
            assert_eq!(&decoded, contents);
            assert_eq!(
                fs::read(&paths[visited]).unwrap(),
                *contents,
                "input unchanged"
            );
            visited += 1;
            Ok(true)
        })
        .unwrap();
    assert_eq!(visited, samples.len());
    let bytes = fs::read(&output).unwrap();
    for (name, _) in &samples {
        let utf16: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(!bytes.windows(name.len()).any(|w| w == name.as_bytes()));
        assert!(!bytes.windows(utf16.len()).any(|w| w == utf16));
    }
    assert_eq!(
        progress.bytes_done.load(Ordering::Relaxed),
        samples.iter().map(|(_, b)| b.len() as u64).sum::<u64>()
    );
    assert!(
        fs::metadata(output).unwrap().len() < 600_000,
        "compressible inputs should shrink"
    );
}

#[test]
fn repeated_archives_use_different_random_salts() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("private.txt");
    fs::write(&source, "Private text").unwrap();
    let first = dir.path().join("first.7z");
    let second = dir.path().join("second.7z");
    for output in [&first, &second] {
        create_archive(
            std::slice::from_ref(&source),
            output,
            "test password",
            &Progress::default(),
        )
        .unwrap();
    }
    assert_ne!(fs::read(first).unwrap(), fs::read(second).unwrap());
}

#[test]
fn rejects_missing_inputs_passwords_folders_and_wrong_extension() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("input.txt");
    fs::write(&source, "original").unwrap();
    let output = dir.path().join("result.7z");
    assert!(create_archive(&[], &output, "pw", &Progress::default()).is_err());
    assert!(
        create_archive(
            std::slice::from_ref(&source),
            &output,
            "",
            &Progress::default()
        )
        .is_err()
    );
    assert!(
        create_archive(
            &[dir.path().to_path_buf()],
            &output,
            "pw",
            &Progress::default()
        )
        .is_err()
    );
    assert!(
        create_archive(
            &[dir.path().join("missing.txt")],
            &output,
            "pw",
            &Progress::default()
        )
        .is_err()
    );
    assert!(
        create_archive(
            &[source],
            &dir.path().join("result.txt"),
            "pw",
            &Progress::default()
        )
        .is_err()
    );
    assert!(!output.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn never_overwrites_an_existing_file_or_input() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("input.7z");
    fs::write(&source, "keep input").unwrap();
    let output = dir.path().join("existing.7z");
    fs::write(&output, "keep output").unwrap();
    assert!(
        create_archive(
            std::slice::from_ref(&source),
            &output,
            "pw",
            &Progress::default()
        )
        .is_err()
    );
    assert!(
        create_archive(
            std::slice::from_ref(&source),
            &source,
            "pw",
            &Progress::default()
        )
        .is_err()
    );
    assert_eq!(fs::read_to_string(source).unwrap(), "keep input");
    assert_eq!(fs::read_to_string(output).unwrap(), "keep output");
}

#[test]
fn rejects_conflicting_names_without_silently_losing_files() {
    let dir = tempdir().unwrap();
    fs::create_dir(dir.path().join("other")).unwrap();
    let first = dir.path().join("file.txt");
    let second = dir.path().join("other/FILE.txt");
    fs::write(&first, "first").unwrap();
    fs::write(&second, "second").unwrap();
    let output = dir.path().join("result.7z");
    let error = create_archive(&[first, second], &output, "pw", &Progress::default()).unwrap_err();
    assert!(error.to_string().contains("same name"));
    assert!(!output.exists());
}

#[test]
fn cancellation_does_not_publish_an_archive() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("input.txt");
    fs::write(&source, "original").unwrap();
    let output = dir.path().join("result.7z");
    let progress = Progress::default();
    progress.cancelled.store(true, Ordering::Relaxed);
    assert!(create_archive(&[source], &output, "pw", &progress).is_err());
    assert!(!output.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(windows)]
#[test]
fn a_locked_input_cleans_up_the_partial_archive() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempdir().unwrap();
    let first = dir.path().join("first.txt");
    let locked = dir.path().join("locked.txt");
    fs::write(&first, "written before the error").unwrap();
    fs::write(&locked, "locked input").unwrap();
    let _lock = File::options()
        .read(true)
        .share_mode(0)
        .open(&locked)
        .unwrap();
    let output = dir.path().join("result.7z");
    assert!(create_archive(&[first, locked], &output, "pw", &Progress::default()).is_err());
    assert!(!output.exists());
    assert_eq!(
        fs::read_dir(dir.path()).unwrap().count(),
        2,
        "no temporary archive left"
    );
}

#[test]
#[ignore = "requires SEVEN_ZIP_EXE pointing to an installed 7z.exe"]
fn independent_7zip_hides_names_and_decrypts_with_password() {
    use std::process::Command;
    let executable = PathBuf::from(std::env::var_os("SEVEN_ZIP_EXE").expect("Set SEVEN_ZIP_EXE"));
    let dir = tempdir().unwrap();
    let paths: Vec<_> = ["notes.txt", "empty.txt", "résumé-日本語.txt"]
        .into_iter()
        .map(|name| {
            let path = dir.path().join(name);
            fs::write(
                &path,
                if name == "empty.txt" {
                    ""
                } else {
                    "Private sample contents"
                },
            )
            .unwrap();
            path
        })
        .collect();
    let output = dir.path().join("encrypted.7z");
    create_archive(&paths, &output, "test-only-password", &Progress::default()).unwrap();
    let listing = Command::new(&executable)
        .args(["l", "-slt", "-sccUTF-8", "-ptest-only-password"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(listing.status.success());
    let listing = String::from_utf8_lossy(&listing.stdout);
    assert!(listing.contains("7zAES:19"), "{listing}");
    for path in &paths {
        assert!(listing.contains(path.file_name().unwrap().to_str().unwrap()));
    }
    // Suppress stdin so a missing password cannot leave the test waiting for a prompt.
    for password_args in [vec![], vec!["-pwrong-password"]] {
        let hidden = Command::new(&executable)
            .args(["l", "-slt", "-sccUTF-8"])
            .args(password_args)
            .arg(&output)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(!hidden.status.success());
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&hidden.stdout),
            String::from_utf8_lossy(&hidden.stderr)
        );
        for path in &paths {
            assert!(
                !text.contains(path.file_name().unwrap().to_str().unwrap()),
                "{text}"
            );
        }
    }
    let good = Command::new(&executable)
        .args(["t", "-ptest-only-password"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        good.status.success(),
        "{}",
        String::from_utf8_lossy(&good.stdout)
    );
    let bad = Command::new(&executable)
        .args(["t", "-pwrong-password"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(!bad.status.success());
    let extracted = dir.path().join("extracted");
    let extraction = Command::new(&executable)
        .args(["x", "-ptest-only-password", "-y"])
        .arg(format!("-o{}", extracted.display()))
        .arg(&output)
        .output()
        .unwrap();
    assert!(extraction.status.success());
    for path in paths {
        assert_eq!(
            fs::read(&path).unwrap(),
            fs::read(extracted.join(path.file_name().unwrap())).unwrap()
        );
    }
}
