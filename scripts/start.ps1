param(
    [string]$Project = (Join-Path $PSScriptRoot '..\fixtures\sample-paper'),
    [ValidateRange(0,65535)][int]$Port = 47831,
    [switch]$Demo,
    [string]$Library,
    [string]$AgentCAFile,
    [string]$Lan,
    [ValidateRange(1,65535)][int]$LanPort = 47832
)
$ErrorActionPreference = 'Stop'
$projectPath = (Resolve-Path -LiteralPath $Project).Path
if ($Library) { $libraryPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Library) }
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if ($AgentCAFile) {
    $ca = Get-Item -LiteralPath $AgentCAFile
    if ($ca.PSIsContainer) { throw 'AgentCAFile must name a trusted PEM file' }
}
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $env:Path = (Join-Path $env:USERPROFILE '.cargo\bin') + ';' + $env:Path
}
Push-Location -LiteralPath (Join-Path $repo 'web')
try {
    if (-not (Test-Path 'node_modules/.bin/vite.cmd') -or
        -not (Test-Path 'node_modules/@base-ui/react/package.json') -or
        -not (Test-Path 'node_modules/katex/package.json') -or
        -not (Test-Path 'node_modules/react-resizable-panels/package.json') -or
        -not (Test-Path 'node_modules/lucide-react/package.json') -or
        -not (Test-Path 'node_modules/motion/package.json')) {
        & pnpm.cmd install --frozen-lockfile
        if ($LASTEXITCODE -ne 0) { throw 'pnpm install failed' }
    }
    & npm.cmd run build
    if ($LASTEXITCODE -ne 0) { throw 'Web build failed' }
} finally { Pop-Location }
Push-Location -LiteralPath $repo
$priorCodexCA = $env:CODEX_CA_CERTIFICATE
$priorNodeCA = $env:NODE_EXTRA_CA_CERTS
try {
    if ($AgentCAFile) {
        $env:CODEX_CA_CERTIFICATE = $ca.FullName
        $env:NODE_EXTRA_CA_CERTS = $ca.FullName
    }
    $hostArgs = @('--project', $projectPath, '--port', "$Port")
    if ($Library) { $hostArgs += @('--library', $libraryPath) }
    if ($Demo) { $hostArgs += '--demo' }
    $cargoArgs = @('run', '--locked', '-p', 'paperpair')
    if ($Lan) {
        $hostArgs += @('--lan', $Lan, '--lan-port', "$LanPort")
        $cargoArgs += @('--target-dir', 'target/workbench')
    }
    & cargo @cargoArgs -- @hostArgs
    if ($LASTEXITCODE -ne 0) { throw 'PaperPair exited with an error' }
} finally {
    if ($AgentCAFile) {
        $env:CODEX_CA_CERTIFICATE = $priorCodexCA
        $env:NODE_EXTRA_CA_CERTS = $priorNodeCA
    }
    Pop-Location
}
