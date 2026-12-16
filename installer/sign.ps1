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

$params = @{
  Endpoint                          = $env:SIGN_ENDPOINT
  CodeSigningAccountName            = $env:SIGN_ACCOUNT
  CertificateProfileName            = $env:SIGN_PROFILE
  Files                             = $File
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
$sig = Get-AuthenticodeSignature -FilePath $File
if ($sig.Status -ne 'Valid') {
  throw "$File is not validly signed after signing: $($sig.Status) $($sig.StatusMessage)"
}
Write-Host "Signed $File by $($sig.SignerCertificate.Subject)"
