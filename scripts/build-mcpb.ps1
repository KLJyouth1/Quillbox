# Build a Windows MCPB bundle (.mcpb) and matching MCP Registry server.json for Quillbox.
# Pure PowerShell 5.1+ compatible; ASCII-only by design so no BOM/encoding issues occur.
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build-mcpb.ps1
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build-mcpb.ps1 -Version 0.1.0 -OutDir dist/mcpb
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build-mcpb.ps1 -BinaryPath E:/cargo-target/release/quillbox-mcp.exe -SkipBuild
[CmdletBinding()]
param(
    [string]$BinaryPath = "",
    [string]$Version = "0.1.0",
    [string]$OutDir = "dist/mcpb",
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)

$repoRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot "..")).Path
if ([System.IO.Path]::IsPathRooted($OutDir)) {
    $outDirFull = [System.IO.Path]::GetFullPath($OutDir)
} else {
    $outDirFull = [System.IO.Path]::GetFullPath((Join-Path $repoRoot $OutDir))
}
New-Item -ItemType Directory -Force -Path $outDirFull | Out-Null

function Find-QuillboxBinary {
    param(
        [string]$Explicit,
        [string]$Root,
        [switch]$Skip
    )

    if (-not [string]::IsNullOrWhiteSpace($Explicit)) {
        $candidate = $null
        if (Test-Path -LiteralPath $Explicit -PathType Leaf) {
            $candidate = (Resolve-Path -LiteralPath $Explicit).Path
        } else {
            $underRoot = Join-Path $Root $Explicit
            if (Test-Path -LiteralPath $underRoot -PathType Leaf) {
                $candidate = (Resolve-Path -LiteralPath $underRoot).Path
            }
        }
        if ([string]::IsNullOrWhiteSpace($candidate) -or -not (Test-Path -LiteralPath $candidate -PathType Leaf)) {
            [Console]::Error.WriteLine("[mcpb] ERROR: -BinaryPath was provided but file does not exist: $Explicit")
            exit 1
        }
        return (Get-Item -LiteralPath $candidate).FullName
    }

    $cargoTarget = $env:CARGO_TARGET_DIR
    if (-not [string]::IsNullOrWhiteSpace($cargoTarget)) {
        if (-not [System.IO.Path]::IsPathRooted($cargoTarget)) {
            $cargoTarget = Join-Path $Root $cargoTarget
        }
    } else {
        $cargoTarget = Join-Path $Root "target"
    }
    $releaseDir = Join-Path $cargoTarget "release"
    $exePath = Join-Path $releaseDir "quillbox-mcp.exe"

    if (-not (Test-Path -LiteralPath $exePath -PathType Leaf)) {
        if ($Skip) {
            [Console]::Error.WriteLine("[mcpb] ERROR: Binary not found at $exePath and -SkipBuild was set.")
            exit 1
        }
        Write-Host "[mcpb] Binary not found at $exePath; building quillbox-mcp (release, offline)..."
        Push-Location -LiteralPath $Root
        try {
            $msvcScript = Join-Path $Root "scripts/cargo-msvc.ps1"
            if (Test-Path -LiteralPath $msvcScript -PathType Leaf) {
                & powershell -NoProfile -ExecutionPolicy Bypass -File $msvcScript build -p quillbox-mcp --release --offline
            } else {
                & cargo build -p quillbox-mcp --release --offline
            }
            if ($LASTEXITCODE -ne 0) {
                [Console]::Error.WriteLine("[mcpb] ERROR: build failed with exit code $LASTEXITCODE.")
                exit 1
            }
        } finally {
            Pop-Location
        }
    }

    if (-not (Test-Path -LiteralPath $exePath -PathType Leaf)) {
        [Console]::Error.WriteLine("[mcpb] ERROR: Binary still missing after build attempt: $exePath")
        exit 1
    }
    return (Get-Item -LiteralPath $exePath).FullName
}

$resolvedBin = Find-QuillboxBinary -Explicit $BinaryPath -Root $repoRoot -Skip:$SkipBuild
$binItem = Get-Item -LiteralPath $resolvedBin
Write-Host ("[mcpb] Using binary: {0} ({1} bytes)" -f $binItem.FullName, $binItem.Length)

$tools = @(
    @{ name = "quillbox_status"; description = "Project overview: managed file counts by status, expired files, stray artifacts, trash items and reference edges. Call first to inspect project state." },
    @{ name = "quillbox_recall"; description = "Chunk-level knowledge recall returning heading path, 1-based line range and snippet. Use line ranges with quillbox_read; if found=false, report honestly instead of guessing. Supports as_of and explain." },
    @{ name = "quillbox_list"; description = "List managed files filtered by status, kind, expiry or keyword query." },
    @{ name = "quillbox_read"; description = "Read a managed file body by id, relative path or filename, optionally restricted to line_start..line_end." },
    @{ name = "quillbox_write_doc"; description = "Write a doc, report, script, log or knowledge card into managed .quillbox directories with identity metadata. Supports explicit supersede for cards; returns near-duplicate hints." },
    @{ name = "quillbox_strays"; description = "List unmanaged stray Markdown files and scripts left in the project root that have not been adopted yet." },
    @{ name = "quillbox_adopt"; description = "Move stray root files into managed directories while preserving declared kind/status; supports dry_run preview and keeps original path in origin." },
    @{ name = "quillbox_guard"; description = "Disk guard report: free space and waterline level, managed directory usage, reclaimable space and duplicate-content groups with suggestions." },
    @{ name = "quillbox_reuse"; description = "Find reusable scripts in project and global library before writing new ones. Returns candidates with rel_path, snippet and tags." },
    @{ name = "quillbox_import"; description = "Import a .qbpkg knowledge bundle into managed directories (docs, scripts, cards, archive). Skips identical files by default; supports dry_run." },
    @{ name = "quillbox_handoff"; description = "Generate a structured handoff package (Markdown): current state, open risks, recent changes, key knowledge and next steps for the next session or agent." },
    @{ name = "quillbox_audit"; description = "Read-only audit report for the last N days: event statistics and timeline (adopt, status change, expiry, archive, supersede, trash), managed file overview and lint summary." },
    @{ name = "quillbox_context"; description = "Assemble a token-budgeted context pack (Markdown with source#Lstart-end citations) without exceeding the given token budget. Query before answering." },
    @{ name = "quillbox_preflight"; description = "Completion gate combining lint (broken links, secrets/PII, duplicates, polarity conflicts, expiry) and stray artifacts. Returns ok/errors/warns; agents must run before declaring done." },
    @{ name = "quillbox_propose"; description = "Register a pending proposal (gc, trash_purge, adopt_all, cache_clean) with preview only. Never executes side effects; only a human can run qb approve or approve in the desktop app." },
    @{ name = "quillbox_proposals"; description = "List the proposal ledger with pending, approved and rejected states and outcomes. Read-only." },
    @{ name = "quillbox_lint"; description = "Read-only project health check: broken links, secrets/PII leaks, duplicates, polarity conflicts, stale items, orphans, missing TTL and index drift, with fix hints." },
    @{ name = "quillbox_gc_preview"; description = "Preview expired report/log files that would move to trash. Never deletes anything; actual execution requires human qb gc --yes or desktop confirmation." }
)
if ($tools.Count -ne 18) {
    throw "[mcpb] Internal error: core tool list must contain exactly 18 tools."
}

$manifest = [ordered]@{
    manifest_version = "0.3"
    name = "quillbox"
    display_name = "Quillbox"
    version = $Version
    description = "Local-first knowledge base and document inbox for AI agents over MCP stdio."
    long_description = "Quillbox collects agent-generated documents and scripts into managed .quillbox storage with identity and lifecycle metadata, chunk-level recall, token-budgeted context packs, knowledge cards with supersede chains, and proposal-based human-in-the-loop governance."
    author = [ordered]@{ name = "Quillbox Contributors" }
    license = "MIT"
    repository = [ordered]@{
        type = "git"
        url = "https://github.com/KLJyouth1/Quillbox"
    }
    keywords = @("memory", "knowledge", "local-first", "agent")
    server = [ordered]@{
        type = "binary"
        entry_point = "quillbox-mcp.exe"
        mcp_config = [ordered]@{
            command = '${__dirname}/quillbox-mcp.exe'
            args = @("--path", '${workspaceFolder}', "--profile", "core")
            env = @{}
        }
    }
    tools = $tools
}

$readmeContent = @"
# Quillbox MCP Bundle (Windows x64)

Local-first MCP knowledge base and document inbox for AI agents (MIT License).
Repository: https://github.com/KLJyouth1/Quillbox

## Contents

- quillbox-mcp.exe : MCP stdio server binary (no Rust toolchain or external service required)
- manifest.json    : MCPB bundle manifest (manifest_version 0.3)

## Default MCP configuration

command: quillbox-mcp.exe
args:    ["--path", "<project-directory>", "--profile", "core"]

By default --profile core exposes 18 tools. --profile readonly exposes 8 read-only
inspection tools; --profile full exposes 22 tools (adds doctor, hook_test, disk_ledger,
review_queue). Environment variable QUILLBOX_MCP_PROFILE can also select core|readonly|full
(CLI --profile takes precedence). QUILLBOX_MCP_MAX_RETURN_TOKENS (default 8000) controls
oversized result offload to .quillbox/cache/mcp-out/.

Approval of proposals is human-only (CLI qb approve <id> or desktop app); no MCP approve tool exists.
"@

$serverDescription = "Local-first MCP knowledge base and document inbox with human-in-the-loop governance"
if ($serverDescription.Length -gt 100) {
    throw "[mcpb] Internal error: server description exceeds 100 characters."
}

$serverJsonObj = [ordered]@{
    '$schema' = "https://static.modelcontextprotocol.io/schemas/2025-12-11/server.schema.json"
    name = "io.github.KLJyouth1/quillbox"
    description = $serverDescription
    version = $Version
    repository = [ordered]@{
        url = "https://github.com/KLJyouth1/Quillbox"
        source = "github"
    }
    packages = @(
        [ordered]@{
            registryType = "mcpb"
            identifier = "https://github.com/KLJyouth1/Quillbox/releases/download/v$Version/quillbox-$Version.mcpb"
            version = $Version
            fileSha256 = ""
            transport = [ordered]@{
                type = "stdio"
            }
        }
    )
}

$stageDir = Join-Path $outDirFull ("stage-" + $PID)
if (Test-Path -LiteralPath $stageDir) {
    $existingStageFull = [System.IO.Path]::GetFullPath($stageDir)
    if (-not $existingStageFull.StartsWith($outDirFull, [System.StringComparison]::OrdinalIgnoreCase) -or -not (Split-Path -Leaf $existingStageFull).StartsWith("stage-")) {
        throw "[mcpb] Refusing to clean unexpected staging path: $existingStageFull"
    }
    Remove-Item -LiteralPath $existingStageFull -Recurse -Force
}

try {
    New-Item -ItemType Directory -Force -Path $stageDir | Out-Null
    Copy-Item -LiteralPath $binItem.FullName -Destination (Join-Path $stageDir "quillbox-mcp.exe") -Force

    $manifestJson = $manifest | ConvertTo-Json -Depth 20
    [System.IO.File]::WriteAllText((Join-Path $stageDir "manifest.json"), $manifestJson, $utf8NoBom)
    [System.IO.File]::WriteAllText((Join-Path $stageDir "README.md"), $readmeContent, $utf8NoBom)

    $zipPath = Join-Path $outDirFull ("quillbox-" + $Version + "-pkg-" + $PID + ".zip")
    $mcpbPath = Join-Path $outDirFull ("quillbox-" + $Version + ".mcpb")
    if (Test-Path -LiteralPath $zipPath) {
        Remove-Item -LiteralPath $zipPath -Force
    }

    Compress-Archive -Path (Join-Path $stageDir "*") -DestinationPath $zipPath -Force
    Move-Item -LiteralPath $zipPath -Destination $mcpbPath -Force

    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $mcpbPath).Hash.ToLowerInvariant()
    $serverJsonObj.packages[0].fileSha256 = $hash

    $serverJsonText = $serverJsonObj | ConvertTo-Json -Depth 20
    $serverJsonPath = Join-Path $outDirFull "server.json"
    [System.IO.File]::WriteAllText($serverJsonPath, $serverJsonText, $utf8NoBom)

    $mcpbSize = (Get-Item -LiteralPath $mcpbPath).Length
    $serverSize = (Get-Item -LiteralPath $serverJsonPath).Length

    Write-Host ""
    Write-Host "[mcpb] Packaging succeeded."
    Write-Host ("[mcpb] Bundle file : {0}" -f $mcpbPath)
    Write-Host ("[mcpb] Bundle size : {0} bytes" -f $mcpbSize)
    Write-Host ("[mcpb] SHA-256     : {0}" -f $hash)
    Write-Host ("[mcpb] server.json : {0} ({1} bytes, UTF-8 no BOM)" -f $serverJsonPath, $serverSize)
    Write-Host ("[mcpb] Registry package identifier URL: https://github.com/KLJyouth1/Quillbox/releases/download/v{0}/quillbox-{0}.mcpb" -f $Version)
} finally {
    if (Test-Path -LiteralPath $stageDir) {
        $stageFull = [System.IO.Path]::GetFullPath($stageDir)
        if ($stageFull.StartsWith($outDirFull, [System.StringComparison]::OrdinalIgnoreCase) -and (Split-Path -Leaf $stageFull).StartsWith("stage-") -and $stageFull -ne [System.IO.Path]::GetPathRoot($stageFull)) {
            Remove-Item -LiteralPath $stageFull -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}
