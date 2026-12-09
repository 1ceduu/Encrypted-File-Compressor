# Secure ZIP

A small, offline Windows desktop application written in Rust. It does one thing:
compress selected files into an AES-256 password-encrypted **7z archive**, protecting
both the file contents and the filenames inside it.

Version 0.2 switches output from `.zip` to `.7z` because standard AES ZIP encryption
leaves filenames visible. Existing ZIPs are unchanged; create a new `.7z` archive
from your original files to protect their names. The executable retains its name,
`Secure ZIP.exe`.

## Run

Open `dist/Secure ZIP.exe`. No installation, Rust toolchain, or separate 7-Zip
installation is needed to create archives.

1. Drag individual files into the window, or click **Choose files**.
2. Click **Choose where to export…** to select the output folder and `.7z` filename.
   Choose a new filename; existing files are never overwritten.
3. Enter a password. Use **Show password** to check it if needed.
4. Click **Secure archive** and wait for the success message.

Open the result through **7-Zip File Manager**. The password is required before
the filenames can be displayed, as well as to extract the files.

The password field clears when compression starts. Original files stay untouched.
Closing the app during compression stops the job and removes its temporary output.
Folders, extraction, and other archive formats are intentionally outside this app's scope.
Files with matching names must be renamed before adding them together.

## Encryption and compatibility

- 7z uses LZMA2 compression and AES-256 encryption, with fresh random salts and IVs
  for each file stream and separately for the archive header. Password derivation
  uses the standard 7-Zip work factor of 2^19 SHA-256 rounds. The implementation
  comes from the `sevenz-rust2` crate, not custom cryptography.
- Header encryption protects filenames and per-file metadata. The outer archive's
  own filename and total size are still visible on disk.
- Open the result with 7-Zip. Windows File Explorer cannot open these encrypted archives.
- There is no password recovery. Short or predictable passwords can be guessed offline.
- Files and passwords are not uploaded or saved in application settings. The UI
  password buffer and worker password are cleared on release where feasible; this
  does not promise erasure of every copy made by the OS, UI, or cryptography libraries.
- Output is streamed to a temporary encrypted file in the destination directory,
  flushed, and published without replacing an existing path. Normal failures clean
  it up; a forced process termination or power loss can leave a `.secure-zip-*.tmp` file.
- Already compressed files (such as JPEGs and videos) may not become smaller.

## Build and verify

Requires Rust 1.95+ with the `x86_64-pc-windows-msvc` toolchain and Visual Studio
C++ Build Tools. The release uses a static C runtime and opens without a console.

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
$env:SEVEN_ZIP_EXE = 'C:\Program Files\7-Zip\7z.exe'
cargo test independent_7zip -- --ignored
cargo build --release --locked
New-Item -ItemType Directory -Force dist
Copy-Item target/release/secure-zip.exe 'dist/Secure ZIP.exe'
```

The automated checks cover filename privacy with correct/wrong/missing passwords,
empty and Unicode files, compression, randomized encryption, preservation of originals,
filename collisions, cancellation, and cleanup after a locked input. The independent
7-Zip test checks that listing fails without the correct password, that internal names
are not leaked, and that extraction with the correct password reproduces the inputs.

The interface uses `eframe`/`egui` and native file dialogs via `rfd`. The 7z engine
is in `src/archive.rs`, separate from the UI in `src/main.rs`.
