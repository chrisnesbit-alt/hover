# Runs only as the disposable child of the windows_check example.
$ErrorActionPreference = 'Stop'
if ($env:HOVER_FIXTURE_ID -notmatch '^[a-f0-9]{32}$') { throw 'Missing fixture ID' }
Add-Type -AssemblyName System.Windows.Forms
[System.Windows.Forms.Application]::EnableVisualStyles()

function New-Sample($label) {
    $form = New-Object System.Windows.Forms.Form
    $form.StartPosition = 'CenterScreen'
    $form.FormBorderStyle = 'FixedDialog'
    $form.ClientSize = New-Object Drawing.Size(440, 240)
    $form.MaximizeBox = $false
    $form.MinimizeBox = $false
    $button = New-Object System.Windows.Forms.Button
    $button.Text = $label
    $button.SetBounds(68, 85, 304, 70)
    $form.Controls.Add($button)
    return $form
}

$first = New-Sample 'Start check'
$second = New-Sample 'Other sample'
$script:refreshes = 0
$script:other = 0
function Update-Counts {
    $tally = "$env:HOVER_FIXTURE_ID $script:refreshes $script:other"
    $first.Text = "Hover sample $tally"
    $second.Text = "Hover other $tally"
}
$first.Text = "Hover sample $env:HOVER_FIXTURE_ID ready"
# Request activation once, only for the newly opened fixture. No focus recovery.
$first.Add_Shown({ $first.Activate() })
# Put the decoy at the exact same coordinates. A stale click would hit its button.
$swap = New-Object System.Windows.Forms.Timer
$swap.Interval = 1800
$swap.Add_Tick({
    $swap.Stop()
    if ([System.Windows.Forms.Form]::ActiveForm -ne $first) { $first.Close(); return }
    $second.StartPosition = 'Manual'
    $second.Location = $first.Location
    $second.Show($first)
    $second.Activate()
})
$first.Controls[0].Add_Click({
    if ($first.Controls[0].Text -eq 'Start check') {
        $first.Controls[0].Text = 'Refresh sample'
        Update-Counts
        return
    }
    $script:refreshes++
    $first.Controls[0].Text = 'Refresh verified'
    Update-Counts
    $swap.Start()
})
$second.Controls[0].Add_Click({ $script:other++; Update-Counts })
$second.Add_FormClosed({ $first.Close() })
$timeout = New-Object System.Windows.Forms.Timer
$timeout.Interval = 95000
$timeout.Add_Tick({ $first.Close() })
$timeout.Start()
[System.Windows.Forms.Application]::Run($first)
