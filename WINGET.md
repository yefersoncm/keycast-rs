# Publishing to winget

This documents how to list KeyCast in the **Windows Package Manager** (`winget
install Yeferson.KeyCast`).

> **Status:** v0.3.0 **submitted** — the repo is public, the v0.3.0 installer is a
> public release asset, and the manifests in [`winget/`](winget/) were submitted as
> [microsoft/winget-pkgs#388083](https://github.com/microsoft/winget-pkgs/pull/388083)
> (awaiting Microsoft's automated validation / review). Once merged,
> `winget install Yeferson.KeyCast` works. The steps below are the recipe for this
> and future versions.

## Prerequisites

1. ✅ **A public download.** The repo is now public and the v0.3.0 installer is a
   public GitHub Release asset, so `InstallerUrl` resolves anonymously.
2. ✅ **An installer with a stable URL + SHA-256.** Provided by `release.yml`
   (`keycast-<version>-setup.exe` + `checksums.txt`).
3. **Recommended (not required): a signed installer.** winget accepts unsigned
   installers, but signed ones face less friction and avoid the SmartScreen
   "unknown publisher" warning for users. See [SIGNING.md](SIGNING.md).

## One-time / per-release steps

Easiest path is [`wingetcreate`](https://github.com/microsoft/winget-create) (or
[`komac`](https://github.com/russellbanks/Komac)), which fills the SHA-256, validates,
and opens the PR for you:

```pwsh
winget install Microsoft.WingetCreate

# Generate/refresh from a published release asset (auto-computes the hash):
wingetcreate update Yeferson.KeyCast `
  --version 0.3.0 `
  --urls https://github.com/yefersoncm/keycast-rs/releases/download/v0.3.0/keycast-0.3.0-setup.exe `
  --submit   # opens the PR to microsoft/winget-pkgs (needs a GitHub token)
```

Manual alternative:

1. Fill `InstallerSha256` in `winget/Yeferson.KeyCast.installer.yaml` from
   `target/dist/checksums.txt` (the `...-setup.exe` line) and confirm `InstallerUrl`.
2. Validate locally: `winget validate --manifest winget\`
3. Test the install from the local manifests:
   `winget install --manifest winget\`
4. Fork [`microsoft/winget-pkgs`](https://github.com/microsoft/winget-pkgs), copy the
   three files to `manifests/y/Yeferson/KeyCast/0.3.0/`, and open a PR. Automated
   validation runs on the PR; fix anything it flags.

## Keeping it updated

Each release needs a new manifest version. Once public, this can be automated by
adding a `wingetcreate update ... --submit` (or Komac) step to `release.yml`, gated on
a `WINGET_TOKEN` secret — the same pattern used for optional signing. Until then, run
the `wingetcreate update` command above after each release.

## Notes

- `PackageIdentifier` is `Yeferson.KeyCast`; the Inno installer is detected as
  `InstallerType: inno` and installs **per-user** (`Scope: user`).
- `ProductCode` mirrors Inno's `{AppId}_is1` uninstall key so winget tracks
  installs/upgrades correctly. If you ever change `AppId` in `installer/keycast.iss`,
  update it here too.
