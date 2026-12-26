# Run the opt-in Rust tests against a new loopback-only PostgreSQL cluster.
# Example: .\scripts\test-postgres.ps1 -PgBin 'C:\Program Files\PostgreSQL\17\bin'
param([string]$PgBin)

$ErrorActionPreference = 'Stop'
if (!$PgBin) {
    $command = Get-Command initdb.exe -CommandType Application | Select-Object -First 1
    $PgBin = Split-Path -Parent $command.Path
}
$initdb = (Get-Item -LiteralPath (Join-Path $PgBin 'initdb.exe')).FullName
$pgctl = (Get-Item -LiteralPath (Join-Path $PgBin 'pg_ctl.exe')).FullName
$root = Join-Path ([IO.Path]::GetTempPath()) ("pg-guard-tests-" + [guid]::NewGuid().ToString('N'))
$data = Join-Path $root 'data'
$pidFile = Join-Path $data 'postmaster.pid'
$pwFile = Join-Path $root 'password'
$password = [guid]::NewGuid().ToString('N')

# Never reuse a directory, even if a previous run was interrupted.
New-Item -ItemType Directory -Path $root | Out-Null
try {
    Set-Content -LiteralPath $pwFile -Value $password -Encoding Ascii
    & $initdb -D $data -U postgres -A scram-sha-256 --encoding=UTF8 --locale=C "--pwfile=$pwFile" --no-sync
    if ($LASTEXITCODE -ne 0) { throw 'initdb failed' }
    Remove-Item -LiteralPath $pwFile

    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    try {
        $listener.Start()
        $port = $listener.LocalEndpoint.Port
    } finally { $listener.Stop() }
    & $pgctl -D $data -o "-h 127.0.0.1 -p $port -c shared_buffers=24MB" -l (Join-Path $root 'server.log') -w start
    if ($LASTEXITCODE -ne 0) { throw 'Temporary PostgreSQL server failed to start' }

    $oldPort = $env:PG_GUARD_TEST_PORT
    $oldDb = $env:PG_GUARD_TEST_DATABASE
    $oldPassword = $env:PG_GUARD_TEST_PASSWORD
    Push-Location -LiteralPath (Split-Path $PSScriptRoot -Parent)
    try {
        $env:PG_GUARD_TEST_PORT = $port
        $env:PG_GUARD_TEST_DATABASE = 'postgres'
        $env:PG_GUARD_TEST_PASSWORD = $password
        cargo test --workspace --locked -- --ignored
        if ($LASTEXITCODE -ne 0) { throw 'Integration tests failed' }
    } finally {
        $env:PG_GUARD_TEST_PORT = $oldPort
        $env:PG_GUARD_TEST_DATABASE = $oldDb
        $env:PG_GUARD_TEST_PASSWORD = $oldPassword
        Pop-Location
    }
} finally {
    $target = Get-Item -LiteralPath $root -Force
    if ($target.FullName -ne $root -or ($target.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Unexpected test directory, refusing cleanup of $root"
    }
    if (Test-Path -LiteralPath $pidFile) {
        & $pgctl -D $data -m fast -w stop
        if ($LASTEXITCODE -ne 0 -or (Test-Path -LiteralPath $pidFile)) {
            throw "Cannot verify shutdown, retaining $root"
        }
    }
    Remove-Item -LiteralPath $target.FullName -Recurse -Force
}
