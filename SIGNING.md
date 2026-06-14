# Code signing

KeyCast ships **unsigned** today. The release pipeline (`.github/workflows/release.yml`)
is already wired to sign the executable and the installer with **Azure Trusted
Signing**, but the signing steps are *skipped* until you provision an account and
add the secrets below. Nothing breaks while unsigned — releases just go out with
SHA-256 checksums instead.

## Why (and the honest caveat)

KeyCast installs a global keyboard hook — the same Win32 API keyloggers use — so an
*unknown publisher* binary is the worst case for SmartScreen and antivirus trust. A
signature attaches a **verified publisher identity** to the file, which is the single
biggest credibility win.

Be realistic, though: signing does **not** make the SmartScreen warning vanish
instantly. SmartScreen reputation is built from download/hash prevalence over time;
a freshly-signed, low-prevalence binary can still warn at first. What signing
reliably buys you is the verified name in the UAC/SmartScreen dialog (instead of
"Unknown publisher") and a faster path to reputation.

## Cost & eligibility

- **Azure Trusted Signing** — about **US$9.99/month** (plus negligible per-signature
  cost) on an Azure subscription.
- Open to **individuals/sole proprietors** (no 3-year business history requirement),
  currently for identities in the **US, Canada, EU, and UK**.
- Requires a one-time **identity validation** (hours to a few days).
- Certificates are **short-lived and auto-rotated** (~3 days), so you sign in CI on
  every release rather than holding a long-lived cert/token.

## One-time setup

1. **Create the Trusted Signing resources** in the Azure portal:
   - A *Trusted Signing account* (note its **region**, e.g. East US).
   - A *Certificate profile* of type **Public Trust** (this is the identity that
     appears on the signature).
2. **Complete identity validation** for the account (individual or organization).
3. **Create a service principal** (Microsoft Entra *app registration* + client
   secret) and grant it the **"Trusted Signing Certificate Profile Signer"** role,
   scoped to the Trusted Signing account (or the specific certificate profile).
4. **Add these GitHub repository secrets**
   (*Settings → Secrets and variables → Actions → New repository secret*). The
   release workflow auto-detects them and turns signing on:

   | Secret | Value |
   |--------|-------|
   | `AZURE_TENANT_ID` | Entra tenant (directory) ID of the service principal |
   | `AZURE_CLIENT_ID` | Service principal (app) client ID |
   | `AZURE_CLIENT_SECRET` | Service principal client secret |
   | `AZURE_CODE_SIGNING_ENDPOINT` | Region endpoint, e.g. `https://eus.codesigning.azure.net/` |
   | `AZURE_CODE_SIGNING_ACCOUNT` | Trusted Signing account name |
   | `AZURE_CERT_PROFILE` | Certificate profile name |

That's it — the next `git tag vX.Y.Z && git push --tags` produces a **signed**
`keycast.exe` and `keycast-X.Y.Z-setup.exe`, with checksums recomputed *after*
signing.

## How it works in CI

`release.yml` sets `SIGN_AVAILABLE` to `true` only when all six secrets are present.
When true it installs the [`sign`](https://github.com/dotnet/sign) .NET tool and runs
`sign code trusted-signing` on the binary (before packaging) and on the installer
(after building it). Authentication uses `DefaultAzureCredential`, which reads
`AZURE_TENANT_ID` / `AZURE_CLIENT_ID` / `AZURE_CLIENT_SECRET` from the environment.

> When you provision signing, double-check the `sign code trusted-signing` flag names
> against the version of the tool you install (`sign code trusted-signing --help`) —
> the CLI is young and option names have shifted between releases.

## Signing locally (optional)

You can sign a local build the same way:

```pwsh
dotnet tool install --global sign --prerelease
$env:AZURE_TENANT_ID="..."; $env:AZURE_CLIENT_ID="..."; $env:AZURE_CLIENT_SECRET="..."
sign code trusted-signing target\release\keycast.exe `
  --trusted-signing-endpoint "https://eus.codesigning.azure.net/" `
  --trusted-signing-account "<account>" `
  --trusted-signing-certificate-profile "<profile>"
```

## If you stay unsigned

The free mitigations already in place: embedded version info + icon + manifest, a
statically-linked CRT, published **SHA-256 checksums**, and reproducible CI builds.
Document the SmartScreen *More info → Run anyway* step for users (see the README),
and consider submitting the binary to Microsoft and major AV vendors as a clean file
to seed reputation.
