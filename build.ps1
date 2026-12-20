$ErrorActionPreference = 'Stop'
$flags = $env:RUSTFLAGS
$linker = $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER
Push-Location -LiteralPath $PSScriptRoot
try {
    $hostInfo = rustc -vV
    if ($hostInfo -match 'host: x86_64-pc-windows-gnu') {
        $env:RUSTFLAGS = '-C target-feature=+crt-static -C link-self-contained=yes -C linker-flavor=ld.lld'
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = (Get-Command ld.lld.exe -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
    } elseif ($hostInfo -match 'host: x86_64-pc-windows-msvc') {
        $env:RUSTFLAGS = '-C target-feature=+crt-static'
    } else {
        throw 'Use a Windows x64 Rust toolchain.'
    }
    cargo test --locked
    if ($LASTEXITCODE) { throw 'Rust tests failed.' }
    cargo build --release --locked
    if ($LASTEXITCODE) { throw 'Rust build failed.' }
    Get-FileHash -LiteralPath 'target/release/OpenGamingControl.exe'
} finally {
    $env:RUSTFLAGS = $flags
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = $linker
    Pop-Location
}
