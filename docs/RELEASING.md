# Releasing HandsOff

A release is a `v*` tag on `main`. [`release.yml`](../.github/workflows/release.yml) builds Linux (x86-64, arm64), macOS (arm64, x86-64) and Windows (x86-64), writes an SBOM and `SHA256SUMS`, attests both with Sigstore, and publishes the GitHub release.

## Before tagging

1. CI on `main` is green, `CI / supply chain` included.
2. Set the version in `Cargo.toml`, run `cargo check` to update `Cargo.lock`, and update the version badge in both READMEs. Merge that through a pull request.
3. Check on a real desktop, at least on Windows:
   - `handsoff doctor`
   - click by name, then the same window with `--dry-run`
   - a delete button is held for **Confirm**, clicked by name and by point
   - moving the mouse pauses the session; Escape twice stops it

## Tag

```sh
git switch main && git pull --ff-only
git tag -a v0.5.0 -m v0.5.0
git push origin v0.5.0
```

## After the workflow finishes

1. Download one archive and verify it:

   ```sh
   gh attestation verify handsoff-x86_64-pc-windows-msvc.zip --repo iAlias/HandsOff
   sha256sum -c SHA256SUMS --ignore-missing
   ```

2. Run the install script on a machine that has never had HandsOff.
3. Edit the generated notes: what changed, what is still unsigned or untested.

## If something is wrong

Mark the release as a pre-release so the install scripts stop picking it, then fix and publish a new patch version. Do not move a published tag.

## Not there yet

Windows binaries are not Authenticode-signed. That needs a certificate issued to the maintainer, or acceptance into a programme such as [SignPath Foundation](https://signpath.org/); once there is one, signing goes between the build and the packaging steps of the Windows job.
