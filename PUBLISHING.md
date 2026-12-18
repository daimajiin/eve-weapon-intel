# Publish on GitHub

## First push

1. Create a new GitHub repository named `eve-weapon-intel` (public or private).
   Do not initialize it with another README, license or .gitignore.
2. Extract the source archive. Open a terminal in the folder containing
   `Cargo.toml` and the hidden `.github` directory.
3. If Rust is installed, generate and test with a dependency lockfile:

```sh
cargo generate-lockfile
cargo test --locked --all-targets
```

If Rust is unavailable locally, skip this command. The first Actions run will
generate a shared dependency lockfile; download the `dependency-lock` artifact,
put the extracted `Cargo.lock` beside `Cargo.toml` and commit it before tagging.

4. Replace YOUR_USERNAME with your actual account or organization name.

```sh
git init -b main
git add .
git status --short
git commit -m "Initial release of EVE Weapon Intel"
git remote add origin https://github.com/YOUR_USERNAME/eve-weapon-intel.git
git push -u origin main
```

Check the output of `git status --short` before committing. The test log
fixture must be present, but personal EVE logs, private settings and downloaded
archives must not be included. If publishing through GitHub's web upload,
make sure the hidden workflow directory is included; Git is recommended.

## Create the first release

Wait for the branch build to succeed in the **Actions** tab. If you did not
generate Cargo.lock locally, download and commit it first:

```sh
git add Cargo.lock
git commit -m "Pin Cargo dependencies"
git push
```

The version of this source is 0.6.21. To publish it:

```sh
git tag -a v0.6.21 -m "EVE Weapon Intel 0.6.21"
git push origin v0.6.21
```

The tag starts the same build and test workflow on all three platforms. When
every build succeeds, GitHub Release is created automatically. If that release
already exists, the workflow uploads/replaces its generated assets.

For future releases, update the version in `Cargo.toml` to a new numeric version,
refresh Cargo.lock using `cargo update --workspace`, commit and push. When
upgrading an existing 0.6.0 checkout to 0.6.1 this also adds the new Windows
resource build dependency. The CI prepare job refreshes an existing lockfile
conservatively and distributes it to the matrix jobs.
Create a matching new tag. Do not reuse the previous tag for a new code revision.

## Local packaging

These commands are optional; GitHub Actions performs them automatically.
Use the command appropriate for the native machine, with stable Rust installed.

Windows PowerShell:

```powershell
rustup target add x86_64-pc-windows-msvc
cargo build --locked --release --bins --target x86_64-pc-windows-msvc
./scripts/package-windows.ps1 -Version 0.6.21
```

macOS Apple Silicon:

```sh
rustup target add aarch64-apple-darwin
cargo build --locked --release --bins --target aarch64-apple-darwin
bash scripts/package-unix.sh aarch64-apple-darwin 0.6.21
```

Linux x64:

```sh
rustup target add x86_64-unknown-linux-gnu
cargo build --locked --release --bins --target x86_64-unknown-linux-gnu
bash scripts/package-unix.sh x86_64-unknown-linux-gnu 0.6.21
```

The archives will be in `dist/`. These scripts do not compile Rust, so the
specified release binaries must already exist. Change the version parameter
when bumping the application version.

## Distribution notes

The Windows package is portable and unsigned. The macOS .app has an ad-hoc
signature and only an ARM64 executable; it is not notarized. Publishing with
Developer ID, notarization, Windows Authenticode or installers would require
further setup, including the publisher's own certificates where appropriate.

The Linux package is a portable tar archive, not a .deb, RPM or AppImage.
It depends on the system GUI libraries. Verify the app on your supported
desktop environments before announcing a release.

The existing Cargo manifest specifies MIT. The LICENSE uses the generic
copyright holder "EVE Weapon Intel contributors"; update it to your preferred
copyright attribution before publishing if necessary.
