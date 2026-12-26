# Apple Music Discord Rich Presence (`apple-music-rpc`)

macOS, Windows ve Linux için **Rust** ile yazılmış ultra hafif, tek binary, arka planda çalışan Apple Music Discord Rich Presence aracı.

## Özellikler

- **Tek Kod Tabanı, Platforma Özel Adaptörler:**
  - **macOS:** Resmi `Music.app` (JXA / AppleScript — `Music.app` kapalıysa açmaz, macOS 15.4+ ile tamamen uyumlu)
  - **Windows:** Resmi Microsoft Store **Apple Music** uygulaması (Windows SMTC / WinRT API)
  - **Linux:** **Cider** ve tarayıcı/PWA (`music.apple.com`) (MPRIS / D-Bus, Flatpak & Snap Discord soket desteği)
- **"Listening to" Görünümü:** Discord Activity Type `2` (`Listening`) + gerçek zamanlı ilerleme çubuğu (progress bar) + `status_display_type` desteği
- **Yüksek Çözünürlüklü Albüm Kapağı & Buton:** iTunes Search API üzerinden `512x512` kapak görseli ve *"Listen on Apple Music"* linki + yerel disk önbelleği (cache)
- **Otomatik Yeniden Bağlanma & Düşük Kaynak Tüketimi:** Discord açık değilse bekler, açılınca otomatik bağlanır; şarkı değişmedikçe/sarılmadıkça gereksiz güncelleme göndermez
- **Yerleşik Arka Plan Servisi:** Tek komutla açılışta otomatik başlama (`launchd` / `systemd --user` / Windows Startup)

---

## Kurulum

### macOS & Linux (`install.sh`)
```sh
curl -fsSL https://raw.githubusercontent.com/tuakpina/Apple-Music-Rich-Presence/main/install.sh | sh
```

### Windows (`install.ps1` — PowerShell)
```powershell
irm https://raw.githubusercontent.com/tuakpina/Apple-Music-Rich-Presence/main/install.ps1 | iex
```

### Homebrew (macOS & Linux)
`packaging/homebrew/apple-music-rpc.rb` formülü kendi Homebrew tap'inize (`homebrew-tap`) eklendikten sonra:
```sh
brew install tuakpina/tap/apple-music-rpc
brew services start apple-music-rpc
```

### Kaynak Koddan Derleme
```sh
cargo install --path .
```

---

## Hızlı Başlangıç

`install.sh` veya `install.ps1` çalıştırıldığında kurulum sihirbazı otomatik açılır. Dilediğiniz zaman tekrar çalıştırabilirsiniz:

```sh
apple-music-rpc setup
```

Sihirbaz:
1. Gömülü varsayılan Apple Music profilini kullanmanızı **veya** kendi Discord Application ID'nizi kolayca girmenizi sağlar (gerekirse Discord Developer Portal'ı tarayıcıda otomatik açar ve ID formatını doğrular).
2. İşletim sisteminize göre arka plan servisini (`launchd` / `systemd --user` / Windows Startup) tek onayda kurup başlatır.

> **Geliştirici / Dağıtım Notu:** `src/config.rs` içindeki `DEFAULT_CLIENT_ID` sabitine kendi oluşturduğunuz herkese açık *"Apple Music"* Discord Application ID'sini yazıp release alırsanız, son kullanıcılar hiçbir ID girmeden doğrudan **"aç ve kullan"** deneyimi alır (isteyen kullanıcı yine `apple-music-rpc setup` ile kendi ID'sini girebilir).

### Manuel Komutlar
```sh
# Medya okuyucuyu test et (Discord gerekmez)
apple-music-rpc test-player

# Ön planda çalıştır
apple-music-rpc run

# Arka plan servisi yönetimi
apple-music-rpc service install
apple-music-rpc service status
apple-music-rpc service uninstall
```

---

## Yapılandırma (`config.toml`)

Ayar dosyasının yerini görmek ve düzenlemek için:
```sh
apple-music-rpc config show
apple-music-rpc config path
```

Örnek ayar komutları:
```sh
# Duraklatıldığında Discord durumunu temizle (varsayılan: true)
apple-music-rpc config set --clear-on-pause true

# Üye listesinde görünen satır: name ("Apple Music"), artist ("Sanatçı"), track ("Şarkı")
apple-music-rpc config set --status-display artist

# Kontrol aralığı (saniye)
apple-music-rpc config set --poll-interval 3
```

---

## Yeni Sürüm Yayınlama (GitHub Actions)

`v*` formatında bir git etiketi gönderdiğinizde `.github/workflows/release.yml` otomatik olarak macOS (`arm64`, `x86_64`), Linux (`x86_64`, `arm64`) ve Windows (`x86_64`) binary'lerini ve `SHA256SUMS.txt` dosyasını GitHub Release olarak yayınlar:

```sh
git tag v0.1.0
git push origin v0.1.0
```
