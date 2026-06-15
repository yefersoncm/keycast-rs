# Code signing

KeyCast ships **unsigned** today. The release pipeline (`.github/workflows/release.yml`)
is already wired to sign the executable and the installer with **Azure Trusted
Signing**, but the signing steps are *skipped* until you provision an account and
add the secrets below. Nothing breaks while unsigned — releases just go out with
SHA-256 checksums instead.

## Reality check (2026) — read before spending money

- **No certificate clears SmartScreen instantly anymore.** As of August 2024
  Microsoft removed EV code-signing's special treatment; **IV, OV, and EV are now
  treated equally** by SmartScreen (Microsoft Learn, *SmartScreen reputation for
  Windows app developers*, 2026‑05‑04). A freshly-signed, low-prevalence binary
  **still warns** on first downloads until reputation accumulates. The only way to
  avoid the warning entirely is the **Microsoft Store** (Microsoft re-signs Store
  apps).
- So signing now buys you exactly one thing: your **verified publisher name** shows
  instead of "Unknown publisher", and reputation starts accumulating across versions
  (if you keep the same identity). For a hobby/OSS app that's a *modest* benefit —
  weigh it against the yearly cost.
- **Don't pay for EV** — its only advantage (instant SmartScreen) is gone, and it's
  organization-oriented and pricey. (EV is still only needed for kernel-mode drivers,
  which this app is not.)

## If you're an individual outside US/CA/EU/UK (e.g. Latin America)

**Azure Trusted Signing is not available to you** (US/Canada/EU/UK identities only;
individual onboarding was paused in 2025). And **OV certs are organization-only** —
as a *persona natural* you need an **IV (Individual Validation)** certificate. Since
June 2023 the key must live on an HSM/token or a **cloud signing service** (a USB
token can't be used on a GitHub-hosted runner), so for CI you need cloud signing.

Realistic options (verify current prices/region acceptance at checkout):

| Option | ~Cost/yr | CI signing | Notes |
|--------|---------|-----------|-------|
| **SSL.com IV + eSigner** | ~$300 (IV $129 + eSigner ~$180) | ✅ official GitHub Action `SSLcom/esigner-codesign` | Individual-eligible, sells globally. The clean CI path. Secrets: `ES_USERNAME`, `ES_PASSWORD`, `CREDENTIAL_ID`, `ES_TOTP_SECRET`. |
| **Certum Open Source** | ~$50–69 | ⚠️ no official Action; SimplySign is GUI + TOTP → self-hosted runner or local/manual signing | Cheapest; individual; worldwide. **Requires proving an open-source project** (this repo qualifies). |
| Microsoft Store | store fee | n/a | The only route with **zero** SmartScreen warnings (MS re-signs). Orthogonal to a cert. |

> **release.yml is currently wired for Azure Trusted Signing** (the `dotnet sign`
> step). If you go with SSL.com or Certum, that signing step must be swapped for the
> provider's (e.g. the `SSLcom/esigner-codesign` action). Ask and it gets adapted.

**Decision (2026-06-15):** deferred — staying unsigned for now (modest benefit vs
cost; SmartScreen warns either way at first). Checksums + a public reproducible-build
repo are the free trust signals in the meantime.

## Why (Azure Trusted Signing path — if you ever qualify)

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
