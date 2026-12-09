param(
  [string] $ScriptPath = 'docs/demo-narration.txt',
  [string] $OutputDirectory = '.local/demo/voice'
)
$ErrorActionPreference = 'Stop'
$chunks = (Get-Content -LiteralPath $ScriptPath -Raw).Trim() -split '\r?\n\r?\n'
if ($chunks.Count -ne 6) { throw 'Expected six narration segments.' }
New-Item -ItemType Directory -Force -Path $OutputDirectory | Out-Null
$folder = (Resolve-Path -LiteralPath $OutputDirectory).Path
$voice = New-Object -ComObject SAPI.SpVoice
$voice.Rate = 1
for ($index = 0; $index -lt $chunks.Count; $index++) {
  $segment = Join-Path $folder ('{0:00}.wav' -f ($index + 1))
  $stream = New-Object -ComObject SAPI.SpFileStream
  $stream.Open($segment, 3, $false)
  $voice.AudioOutputStream = $stream
  [void] $voice.Speak($chunks[$index])
  $stream.Close()
}
