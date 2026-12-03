Register-ArgumentCompleter -Native -CommandName dm, dm.exe -ScriptBlock {
    param($wordToComplete, $commandAst, $cursorPosition)

    $command = [System.Management.Automation.WildcardPattern]::Escape($commandAst.GetCommandName())
    $start = [System.Diagnostics.ProcessStartInfo]::new()
    $start.FileName = (Get-Command $command -CommandType Application -TotalCount 1 -ErrorAction Stop).Source
    $start.UseShellExecute = $false
    $start.WorkingDirectory = $ExecutionContext.SessionState.Path.CurrentFileSystemLocation.Path
    $start.RedirectStandardOutput = $true
    $start.StandardOutputEncoding = [System.Text.Encoding]::UTF8
    $start.Environment['DM_COMPLETE'] = 'powershell'
    $start.ArgumentList.Add('--')
    $start.ArgumentList.Add('dm')

    # Pass literal arguments to dm without evaluating the command line under the cursor.
    $last = $commandAst.CommandElements[0].Extent
    foreach ($element in ($commandAst.CommandElements | Select-Object -Skip 1)) {
        if ($element.Extent.StartOffset -ge $cursorPosition) { break }
        $last = $element.Extent
        if ($last.EndOffset -gt $cursorPosition) {
            $prefix = $last.Text.Substring(0, $cursorPosition - $last.StartOffset)
            $parsed = [System.Management.Automation.Language.Parser]::ParseInput("dm $prefix", [ref]$null, [ref]$null)
            $element = $parsed.EndBlock.Statements[0].PipelineElements[0].CommandElements[1]
        }
        $argumentText = $element.Extent.Text
        if ($element -is [System.Management.Automation.Language.StringConstantExpressionAst]) {
            $argumentText = $element.Value
        } elseif ($element -is [System.Management.Automation.Language.VariableExpressionAst] -and !$element.Splatted) {
            $variablePath = $element.VariablePath
            if ($variablePath.IsVariable -or $variablePath.DriveName -eq 'env') {
                $variable = $ExecutionContext.SessionState.PSVariable.GetValue($variablePath.UserPath)
                if ($variable -is [string]) { $argumentText = $variable }
            }
        }
        $start.ArgumentList.Add($argumentText)
    }
    if ($cursorPosition -gt $last.EndOffset) {
        $start.ArgumentList.Add('')
    }

    $process = [System.Diagnostics.Process]::Start($start)
    try {
        while ($null -ne ($line = $process.StandardOutput.ReadLine())) {
            $value, $helpText = $line -split "`t", 2
            if (-not $helpText) { $helpText = $value }
            $text = $value
            if ($value -notmatch '^[a-zA-Z0-9_./:\\+@-]+$' -or $value -match '^@[^/]+$') {
                $escaped = [System.Management.Automation.Language.CodeGeneration]::EscapeSingleQuotedStringContent($value)
                $text = "'$escaped'"
            }
            [System.Management.Automation.CompletionResult]::new($text, $value, 'ParameterValue', $helpText)
        }
        $process.WaitForExit()
    } finally {
        $process.Dispose()
    }
}
