# Signs one file with Azure Artifact Signing. Used by the release build
# (.github/workflows/build.yml, job "sign") and by Inno Setup's SignTool for
# the setup program and its uninstaller. Needs the ArtifactSigning module (the
# azure/artifact-signing-action step installs it) and an `az login` session;
# the account and profile come from SIGN_ENDPOINT, SIGN_ACCOUNT, SIGN_PROFILE.
param([Parameter(Mandatory)][string]$File)
$ErrorActionPreference = 'Stop'

foreach ($v in 'SIGN_ENDPOINT', 'SIGN_ACCOUNT', 'SIGN_PROFILE') {
  if (-not [Environment]::GetEnvironmentVariable($v)) { throw "$v is not set" }
}

# Inno Setup hands over the uninstaller under a temporary name that isn't .exe;
# the signing client picks its signer by extension, so sign a .exe copy instead.
$target = $File
if ([IO.Path]::GetExtension($File) -ne '.exe') {
  $target = Join-Path ([IO.Path]::GetTempPath()) ("greenline-sign-" + [guid]::NewGuid() + ".exe")
  Copy-Item -LiteralPath $File -Destination $target
}

$params = @{
  Endpoint                          = $env:SIGN_ENDPOINT
  CodeSigningAccountName            = $env:SIGN_ACCOUNT
  CertificateProfileName            = $env:SIGN_PROFILE
  Files                             = $target
  FileDigest                        = 'SHA256'
  TimestampRfc3161                  = 'http://timestamp.acs.microsoft.com'
  TimestampDigest                   = 'SHA256'
  # Only the Azure CLI login (OIDC through azure/login), as the action uses it.
  ExcludeEnvironmentCredential      = $true
  ExcludeWorkloadIdentityCredential = $true
  ExcludeManagedIdentityCredential  = $true
  ExcludeSharedTokenCacheCredential = $true
  ExcludeVisualStudioCredential     = $true
  ExcludeVisualStudioCodeCredential = $true
  ExcludeAzureCliCredential         = $false
  ExcludeAzurePowerShellCredential  = $true
  ExcludeAzureDeveloperCliCredential = $true
  ExcludeInteractiveBrowserCredential = $true
}
Invoke-ArtifactSigning @params

# Don't trust the exit status alone: a file Inno Setup packs must come out signed.
# (Checked on the .exe copy: Windows reads signatures by extension too.)
$sig = Get-AuthenticodeSignature -LiteralPath $target
if ($sig.Status -ne 'Valid') {
  throw "$File is not validly signed after signing: $($sig.Status) $($sig.StatusMessage)"
}
if ($target -ne $File) {
  Copy-Item -LiteralPath $target -Destination $File -Force
  Remove-Item -LiteralPath $target
}
Write-Host "Signed $File by $($sig.SignerCertificate.Subject)"
