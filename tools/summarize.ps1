param(
    [Parameter(Mandatory)][string[]]$Csv,
    [int]$LogicalProcessors = [Environment]::ProcessorCount
)
$ErrorActionPreference = 'Stop'
foreach ($path in $Csv) {
    $samples = @(Import-Csv -LiteralPath $path)
    if (!$samples.Count) { throw "Empty results in $path" }
    $last = $samples[-1]
    $cpu = [double]$last.CpuMs / [double]$last.TimeS
    $summary = [ordered]@{
        Run = [IO.Path]::GetFileNameWithoutExtension($path)
        Samples = $samples.Count
        Seconds = [Math]::Round([double]$last.TimeS, 3)
        CpuMsPerSec = [Math]::Round($cpu, 3)
        CpuPct = [Math]::Round($cpu / (10 * $LogicalProcessors), 5)
    }
    foreach ($metric in 'PrivateWS','WS','Commit','Threads','Handles') {
        $stats = $samples | Measure-Object -Property $metric -Average -Maximum -Minimum
        $summary[$metric] = [Math]::Round($stats.Average, 3)
        $summary["Min$metric"] = [Math]::Round($stats.Minimum, 3)
        $summary["Max$metric"] = [Math]::Round($stats.Maximum, 3)
    }
    $summary['LifetimePeakWS'] = [Math]::Round([double]$last.PeakWS, 3)
    $summary['LifetimePeakCommit'] = [Math]::Round([double]$last.PeakCommit, 3)
    if ($last.SelectedTab -ne '' -and $null -ne $last.SelectedTab) {
        $confirmed = 0
        for ($i = 0; $i -lt $samples.Count; $i++) {
            if ([int]$samples[$i].SelectedTab -eq [Math]::Floor($i / 3) % 7) { $confirmed++ }
        }
        $summary['TabChecksPassed'] = $confirmed
    }
    [pscustomobject]$summary
}
