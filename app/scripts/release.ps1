#Requires -Version 5.1
<#
.SYNOPSIS
  Выпуск HHP2P на GitHub Releases: подписанный NSIS-установщик + latest.json для автообновления.

.PARAMETER Version
  Новая версия (SemVer). Без параметра — поднимает patch: 0.1.3 → 0.1.4.

.PARAMETER Notes
  Описание релиза для GitHub.

.PARAMETER Android
  Дополнительно собрать APK (без подписи updater). Не требуется для автообновления ПК.

.EXAMPLE
  .\release.ps1 -Notes "Первый релиз"

.NOTES
  Ключ подписи updater: %USERPROFILE%\.hhp2p\updater.key (сгенерирован tauri signer generate).
  Сервер автообновления — GitHub Releases (endpoint в tauri.conf.json).
  gh CLI должен быть авторизован (gh auth status).
#>
[CmdletBinding()]
param(
    [string]$Version,
    [string]$Notes = "",
    [switch]$Android
)

$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$appDir = Split-Path -Parent $here
$confPath = Join-Path $appDir 'src-tauri\tauri.conf.json'
$repo = "TheRainOfSoul/HHP2P"

function Get-CurrentVersion {
    $text = [IO.File]::ReadAllText($confPath)
    return [regex]::Match($text, '"version"\s*:\s*"(\d+\.\d+\.\d+)"').Groups[1].Value
}

function Set-Version($newVersion) {
    $old = Get-CurrentVersion
    if ($newVersion -and $newVersion -ne $old) {
        $text = [IO.File]::ReadAllText($confPath)
        $text = [regex]::Replace($text, '"version"\s*:\s*"\d+\.\d+\.\d+"', '"version": "' + $newVersion + '"')
        [IO.File]::WriteAllText($confPath, $text, (New-Object System.Text.UTF8Encoding $false))
        Write-Host "Версия: $old → $newVersion"
        return $newVersion
    }
    return $old
}

function Bump-Patch($v) {
    $p = $v.Split('.')
    "{0}.{1}.{2}" -f $p[0], $p[1], ([int]$p[2] + 1)
}

function Invoke-Checked($label, $block) {
    Write-Host ""
    Write-Host "=== $label ===" -ForegroundColor Cyan
    & $block
    if ($LASTEXITCODE -ne 0) { throw "$label — ошибка (код $LASTEXITCODE)" }
}

# Определяем версию (аргумент или bump patch)
$current = Get-CurrentVersion
if (-not $Version) { $Version = Bump-Patch $current }
Set-Version $Version | Out-Null

# Ключ подписи updater
$key = Join-Path $env:USERPROFILE ".hhp2p\updater.key"
if (-not (Test-Path $key)) { throw "нет ключа подписи $key — сгенерируйте tauri signer generate" }
$env:TAURI_SIGNING_PRIVATE_KEY = [IO.File]::ReadAllText($key)
$pwdFile = Join-Path $env:USERPROFILE ".hhp2p\updater.password"
if (Test-Path $pwdFile) {
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = [IO.File]::ReadAllText($pwdFile).Trim()
} else {
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""
}

Push-Location $appDir
try {
    Invoke-Checked 'Фронт: проверка типов' { npm run check }
    Invoke-Checked 'Windows: tauri build (NSIS + updater артефакт)' { npm run tauri build }

    # cargo-config.toml переносит target на F:
    $targetDir = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory
    $setup = Join-Path $targetDir "release\bundle\nsis\HHP2P_${Version}_x64-setup.exe"
    if (-not (Test-Path $setup)) { throw "нет установщика $setup" }
    $sigPath = "$setup.sig"
    if (-not (Test-Path $sigPath)) { throw "нет подписи $sigPath (createUpdaterArtifacts должен быть true)" }
    $signature = [IO.File]::ReadAllText($sigPath).Trim()

    # latest.json для tauri-plugin-updater: endpoint читает именно его
    $latest = @{
        version   = $Version
        notes     = $Notes
        pub_date  = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
        platforms = @{
            "windows-x86_64" = @{
                signature = $signature
                url       = "https://github.com/$repo/releases/download/v$Version/HHP2P_${Version}_x64-setup.exe"
            }
        }
    } | ConvertTo-Json -Depth 5
    $latestPath = Join-Path $env:TEMP "latest.json"
    [IO.File]::WriteAllText($latestPath, $latest, (New-Object System.Text.UTF8Encoding $false))

    # APK — опционально, только если явно попросили; не идёт через updater.
    # Только aarch64 (99% телефонов) и без AAB — срезает ~65% времени Android-сборки.
    $apkPath = $null
    if ($Android) {
        # npx, а не `npm run tauri --`: npm >=10 парсит `--apk`/`--target` как свои config-флаги
        # и съедает их до скрипта; npx передаёт аргументы в tauri без изменений.
        Invoke-Checked 'Android: tauri android build --apk --target aarch64' { npx tauri android build --apk --target aarch64 }
        # Tauri 2 c upstream keystore собирает подписанный `app-universal-release.apk`;
        # без keystore остаётся `app-universal-release-unsigned.apk`. Берём любой.
        $apkDir = Join-Path $appDir "src-tauri\gen\android\app\build\outputs\apk"
        $apk = Get-ChildItem -Path $apkDir -Recurse -Filter "*release*.apk" -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTime -Descending | Select-Object -First 1 -ExpandProperty FullName
        if ($apk -and (Test-Path $apk)) {
            $apkPath = Join-Path $env:TEMP "HHP2P-${Version}.apk"
            Copy-Item $apk $apkPath -Force
        }
    }

    # GitHub Release
    $notesFile = Join-Path $env:TEMP "hhp2p-release-notes.txt"
    [IO.File]::WriteAllText($notesFile, $Notes, (New-Object System.Text.UTF8Encoding $false))
    $assets = @($setup, $latestPath)
    if ($apkPath) { $assets += $apkPath }
    Write-Host ""
    Write-Host "=== GitHub: выкладываю v$Version ===" -ForegroundColor Cyan
    gh release create "v$Version" $assets --repo $repo --title "HHP2P $Version" --notes-file $notesFile
    if ($LASTEXITCODE -ne 0) { throw "gh release create не удался (exit $LASTEXITCODE)" }
    Write-Host ""
    Write-Host "Готово: https://github.com/$repo/releases/tag/v$Version" -ForegroundColor Green
}
finally {
    Pop-Location
}
