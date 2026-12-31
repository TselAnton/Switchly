# Uses synthetic input only. No Windows configuration or installed application is touched.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/local-report.ps1"
$root = Join-Path ([IO.Path]::GetTempPath()) ("SwitchlyReport-" + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $root
$dest = New-Item -ItemType Directory -Path (Join-Path $root 'out')
try {
    $report = New-LocalReport $dest.FullName '1.2.3'
    $source = Join-Path $root 'pair-local.json'
    $sample = @{version='1.2.3';status='passed';tests=@(@{status='passed'})}
    $sample | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $source
    Invoke-LocalStage 'ok' { Save-PairResult local $source ([datetime]::MinValue) }
    if ($report.stages[0].status -ne 'passed' -or $report.reports.local.count -ne 1) {throw 'Stage not recorded'}
    foreach ($case in 'stale','version','nested','empty','failed') {
        $bad = $sample.Clone()
        $when = [datetime]::MinValue
        switch ($case) {
            stale   { $when = [datetime]::MaxValue }
            version { $bad.version = 'other' }
            nested  { $bad.tests = @(@{status='failed'}) }
            empty   { $bad.tests = @() }
            failed  { $bad.status = 'failed' }
        }
        $bad | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $source
        $caught = $false
        try { Invoke-LocalStage $case { Save-PairResult local $source $when } }
        catch { if ($_.Exception.Message -notmatch '^(Invalid|Stale) report:') {throw}; $caught = $true }
        $saved = Get-Content -LiteralPath $report.file -Raw | ConvertFrom-Json
        if (!$caught -or $saved.status -ne 'failed' -or $saved.stages[-1].status -ne 'failed') {
            throw "Did not reject $case"
        }
    }
} finally {
    # Only the three temporary files created by this test.
    foreach ($file in $source, $report.file, (Join-Path $dest.FullName 'pair-local.json')) {
        if ($file -and (Test-Path -LiteralPath $file)) { Remove-Item -LiteralPath $file }
    }
    [IO.Directory]::Delete($dest.FullName)
    [IO.Directory]::Delete($root)
}

Invoke-LocalStep python -B -c "import sys; assert sys.argv[1:] == ['-p','switchly','--','--ignored']" -p switchly '--' --ignored
$versionLine = Invoke-LocalStep node --version
if ($versionLine -notmatch '^v[0-9]+[.]') { throw 'Single argument was not preserved' }
