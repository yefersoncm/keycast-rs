# Initialize the KeyCast-rs repository locally.
# Run from inside the project directory after extracting the scaffold.

# Verify Rust is installed
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Host "Rust is not installed. Install it from https://rustup.rs/" -ForegroundColor Red
    Write-Host "Or run: winget install Rustlang.Rustup" -ForegroundColor Yellow
    exit 1
}

Write-Host "Rust toolchain found:" -ForegroundColor Green
rustc --version
cargo --version

# Initialize git if not already initialized
if (-not (Test-Path .git)) {
    Write-Host "`nInitializing git repository..." -ForegroundColor Cyan
    git init -b main
    git add .
    git commit -m "Initial scaffold: Hito 1 skeleton with keyboard hook"
    Write-Host "Git repository initialized." -ForegroundColor Green
} else {
    Write-Host "`nGit repository already exists." -ForegroundColor Yellow
}

# First build (this will take a while as it downloads dependencies)
Write-Host "`nRunning first build (this downloads ~50 crates, give it a few minutes)..." -ForegroundColor Cyan
cargo build

if ($LASTEXITCODE -eq 0) {
    Write-Host "`nBuild succeeded! Next steps:" -ForegroundColor Green
    Write-Host "  1. Run the app:           cargo run" -ForegroundColor White
    Write-Host "  2. Run with debug logs:   `$env:RUST_LOG='debug'; cargo run" -ForegroundColor White
    Write-Host "  3. Press any key and watch the console output." -ForegroundColor White
    Write-Host "`nWhen you're ready to push to GitHub:" -ForegroundColor Cyan
    Write-Host "  gh repo create keycast-rs --private --source=. --push" -ForegroundColor White
    Write-Host "  (or use the GitHub web UI to create the remote)" -ForegroundColor Gray
} else {
    Write-Host "`nBuild failed. Common causes:" -ForegroundColor Red
    Write-Host "  - Missing MSVC build tools. Install Visual Studio Build Tools with the C++ workload."
    Write-Host "  - Outdated Rust. Run: rustup update"
}
