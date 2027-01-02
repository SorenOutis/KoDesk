# Windows Code Signing Guide

Signing `kodesk.exe` and the NSIS installer (`KoDesk_*_x64-setup.exe`) removes the Windows SmartScreen *"Windows protected your PC"* warning for buyers.

Local dev builds continue to work unsigned — signing only activates when credentials are present.

---

## Option A: Azure Trusted Signing (Recommended for Indie Launches)

Lowest ongoing cost, cloud-managed keys (no physical USB token), and fast SmartScreen reputation building.

1. Create a **Trusted Signing Account** and **Public Trust Certificate Profile** in Azure.
2. Create an App Registration (Service Principal) with the **Trusted Signing Certificate Profile Signer** role.
3. Add these GitHub repository secrets (**Settings → Secrets and variables → Actions**):
   - `AZURE_TENANT_ID`
   - `AZURE_CLIENT_ID`
   - `AZURE_CLIENT_SECRET`
   - `AZURE_SIGNING_ENDPOINT` (e.g., `https://eus.codesigning.azure.net/`)
   - `AZURE_SIGNING_ACCOUNT`
   - `AZURE_SIGNING_PROFILE`
4. Push a version tag (e.g., `v0.1.0`) or run the **Release Windows** workflow manually.

---

## Option B: Standard OV / EV PFX Certificate

Use this if you already have a `.pfx` code-signing certificate from DigiCert, Sectigo, SSL.com, etc.

### GitHub Actions Secrets
- `WINDOWS_CERT_BASE64` — base64-encoded contents of your `.pfx` file
- `WINDOWS_CERT_PASSWORD` — PFX password
- `WINDOWS_TIMESTAMP_URL` — optional (defaults to `http://timestamp.digicert.com`)

### Local Signing
```powershell
$env:WINDOWS_CERT_PFX_PATH = "C:\path\to\codesign.pfx"
$env:WINDOWS_CERT_PASSWORD = "your-password"
pwsh -File scripts/sign-windows.ps1
```

If neither `WINDOWS_CERT_BASE64` nor `WINDOWS_CERT_PFX_PATH` is set, `scripts/sign-windows.ps1` skips signing and exits `0`.

---

## Verifying a Signed Binary

```powershell
Get-AuthenticodeSignature -FilePath "src-tauri\target\release\bundle\nsis\KoDesk_0.1.0_x64-setup.exe" |
  Format-List Status, StatusMessage, SignerCertificate, TimeStamperCertificate
```

A valid release binary shows `Status : Valid`.

---

## SmartScreen Notes
- Newly issued OV and Trusted Signing certificates may still show an *"Unrecognized app"* prompt briefly until download volume builds reputation.
- EV certificates bypass most initial SmartScreen warnings immediately, at a higher annual cost.
- Always sign **both** `kodesk.exe` and the NSIS installer (`KoDesk_*_x64-setup.exe`) with SHA-256 and an RFC 3161 timestamp so signatures remain valid after the certificate expires.
