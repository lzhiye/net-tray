param([string]$Path)
Add-Type -AssemblyName System.Drawing
$ico = [System.Drawing.Icon]::ExtractAssociatedIcon($Path)
if ($null -ne $ico) {
    Write-Output ("ICON OK: " + $Path + " -> " + $ico.Width + "x" + $ico.Height)
} else {
    Write-Output ("ICON MISSING: " + $Path)
}
