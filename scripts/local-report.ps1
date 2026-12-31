# Dot-source this file from build-local.ps1 or from an isolated test directory.
function New-LocalReport([string]$Directory, [string]$Version) {
    [ordered]@{
        version = $Version
        started = [DateTimeOffset]::UtcNow.ToString('o')
        status = 'running'
        stages = [System.Collections.Generic.List[object]]::new()
        reports = [ordered]@{}
        file = Join-Path $Directory 'pipeline.json'
    }
}

function Write-LocalReport($Report) {
    $Report | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $Report.file -Encoding utf8
}

function Invoke-LocalStage([string]$Title, [scriptblock]$Action) {
    $stage = [ordered]@{ name=$Title; status='running'; seconds=0 }
    $report.stages.Add($stage)
    Write-LocalReport $report
    Write-Host "== $Title =="
    $timer = [Diagnostics.Stopwatch]::StartNew()
    try {
        & $Action
        $stage.status = 'passed'
    } catch {
        $stage.status = 'failed'
        $report.status = 'failed'
        throw
    } finally {
        $stage.seconds = [math]::Round($timer.Elapsed.TotalSeconds, 2)
        Write-LocalReport $report
    }
}

function Save-PairResult([string]$Name, [string]$Source, [datetime]$After) {
    $item = Get-Item -LiteralPath $Source
    if ($item.LastWriteTimeUtc -lt $After) { throw "Stale report: $Source" }
    $result = Get-Content -LiteralPath $Source -Raw | ConvertFrom-Json
    Copy-Item -LiteralPath $Source -Destination (Split-Path $report.file)
    $report.reports[$Name] = [ordered]@{file=$item.Name; status=$result.status; count=$result.tests.Count}
    if ($result.status -ne 'passed' -or $result.version -ne $report.version -or !$result.tests.Count -or
        @($result.tests | Where-Object { $_.status -ne 'passed' }).Count) {
        throw "Invalid report: $Source"
    }
    if ($Name -eq 'graphics') {
        $hash = (Get-FileHash -LiteralPath (Join-Path (Split-Path $report.file) 'Switchly-win-Setup.exe')).Hash
        if ($result.installer_sha256 -ne $hash) { throw 'Installer changed during tests' }
        $report.reports[$Name].installer_sha256 = $hash
        $report.reports[$Name].clean = [ordered]@{'10'=$result.desktop.'10'.clean; '11'=$result.desktop.'11'.clean}
    }
    Write-Host "$Name passed: $($result.tests.Count)"
}

# Do not declare a Program parameter. PowerShell would bind Cargo's -p as its abbreviation.
function Invoke-LocalStep {
    if (!$args.Count) { throw 'Missing executable' }
    $program = $args[0]
    $arguments = @($args | Select-Object -Skip 1)
    & $program @arguments
    if ($LASTEXITCODE) { throw "$program $arguments failed ($LASTEXITCODE)" }
}
