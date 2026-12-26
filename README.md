# ♫ Apple Music Discord Rich Presence (`apple-music-rpc`)

**macOS, Windows ve Linux** için **Rust** ile geliştirilmiş, ultra hafif (~2.5 MB), arka planda çalışan Apple Music Discord Rich Presence uygulaması.

## Öne Çıkan Özellikler

- **Görsel Kontrol Merkezi Arayüzü (`apple-music-rpc ui` / `Apple Music RPC` uygulaması):**
  - Canlı Discord Rich Presence önizlemesi, tek tıkla arka plan servisi kur/başlat/yeniden başlat/kaldır, animasyon teması seçici, şablon editörü, istatistikler ve canlı loglar
  - **Arayüzü kapattığında arka plan servisi çalışmaya devam eder** — arayüz yalnızca ayarları kolayca yönetmek içindir (macOS'ta `~/Applications/Apple Music RPC.app`, Windows'ta Başlat Menüsü kısayolu, Linux'ta masaüstü başlatıcı otomatik oluşur)
- **Gerçek "Listening to" Görünümü:** Discord Activity Type `2` (*Listening*) + canlı ilerleme çubuğu (progress bar) + üye listesinde özel görünüm (`Artist` / `Track` / `Apple Music`)
- **Şarkının Rengine Uyum Sağlayan Dinamik Equalizer Animasyonu (`dynamic`):**
  - Her şarkının albüm kapağından baskın rengi (`dominantColor`) çıkarır ve 4 çubuklu, merkeze sabitlenmiş simetrik açılıp kapanan (`12 / 15 / 11 / 14 pt`, 20 FPS, farklı periyotlu doğal dalga) equalizer GIF'ini o şarkının renginde anında üretir
  - Duraklatıldığında 4 çubuk `4 pt` sabit durağan haline iner
  - Renk kovaları diske önbelleklendiği için ömür boyu en fazla ~30 renk yüklenir (neredeyse sıfır internet tüketimi)
  - İsteğe bağlı sabit temalar: `apple-logo` (Apple Music ikonu), `apple`, `neon`, `emerald`, `mono`, `none`
  - Spotify'daki gibi başlıkta da her zaman küçük Apple Music ikonu görmek için [apple-music.png](assets/badges/apple-music.png) görselini Discord Developer Portal → **App Icon** olarak 1 kez yüklemeniz yeterlidir
- **Özel Metin Şablonları (`--details-format`, `--state-format`, `--album-format`):**
  - Discord'daki tüm metin satırlarını `{title}`, `{artist}`, `{album}`, `{year}`, `{genre}`, `{explicit}`, `{duration}`, `{state_icon}` değişkenleriyle istediğin gibi biçimlendir
- **Dışarıdan Eklenen Şarkılar & Özel Kapaklar (Custom Artwork):**
  - Apple Music'e kendi eklediğin MP3/M4A dosyalarının veya **sonradan adını/kapağını değiştirdiğin** şarkıların **birebir kendi kapağını ve ismini** gösterir
  - Kapak görseli doğrudan Apple Music'ten (`Music.app` / Windows SMTC / Linux MPRIS) çekilir, SHA-256 ile önbelleklenir (her görsel yalnızca 1 kez yüklenir) ve çalarken kapağı değiştirirsen canlı olarak güncellenir
  - Yanlış iTunes eşleşmesini önleyen güven eşiği sayesinde özel şarkılarda alakasız kapak/link çıkmaz
- **Zenginleştirilmiş Albüm Kartı:**
  - iTunes Search API ile `600x600` yüksek çözünürlüklü albüm kapağı ve yerel önbellek (`artwork_cache.json`)
  - Albüm kapağının üzerine gelince **Albüm (Çıkış Yılı) • Müzik Türü** gösterimi (ör. `Born to Die (2012) • Alternative`)
  - Explicit parçalar için zarif `🅴` rozeti
  - Tıklanabilir şarkı & sanatçı başlık linkleri
- **2 Akıllı Discord Butonu:**
  - **1. Buton:** *Listen on Apple Music*
  - **2. Buton (seçilebilir):** *Other Platforms* (**song.link** — Spotify/YouTube Music kullanan arkadaşların tek tıkla kendi uygulamasında açabilir!), *View Artist* veya *Lyrics* (Genius)
- **Akıllı Duraklatma (Pause Timeout):** Şarkıyı kısa süreliğine duraklattığında durumun hemen silinmez; ayarlanan süre boyunca (`30 sn` varsayılan) `⏸ Paused` gösterip sonra temizler
- **Şık Terminal Kartları:**
  - `apple-music-rpc now-playing` (`np`): Renkli canlı şarkı kartı, ilerleme çubuğu, Discord bağlantı durumu ve paylaşım linkleri
  - `apple-music-rpc stats`: Toplam dinleme süresi, en çok dinlenen sanatçılar ve şarkılar
- **3 İşletim Sistemi, Tek Uygulama:**
  - **macOS:** Resmi `Music.app` (JXA — uygulama kapalıysa açmaz)
  - **Windows:** Microsoft Store **Apple Music** uygulaması (Windows SMTC / WinRT)
  - **Linux:** **Cider** ve tarayıcı/PWA (`music.apple.com`) (MPRIS / D-Bus, Flatpak & Snap Discord desteği)
- **Tek Komutla Otomatik Başlatma:** `launchd` (macOS), `systemd --user` (Linux) ve Windows Startup (gizli başlatıcı — terminal penceresi açmaz)

---

## Kurulum (Doğrudan GitHub'dan)

Herhangi bir release/tag beklemeden projeyi doğrudan GitHub'dan çekip kurabilirsiniz.

### macOS & Linux

**Seçenek 1 — Repo'yu klonlayıp kur (Önerilen):**
```sh
git clone https://github.com/tuakpina/Apple-Music-Rich-Presence.git
cd Apple-Music-Rich-Presence
./install.sh
```

**Seçenek 2 — Tek satırlık kurulum:**
```sh
curl -fsSL https://raw.githubusercontent.com/tuakpina/Apple-Music-Rich-Presence/main/install.sh | sh
```

*(Rust kurulu değilse `install.sh` otomatik olarak `rustup` ile kurup derler.)*

### Windows (PowerShell)

**Seçenek 1 — Repo'yu klonlayıp kur (Önerilen):**
```powershell
git clone https://github.com/tuakpina/Apple-Music-Rich-Presence.git
cd Apple-Music-Rich-Presence
.\install.ps1
```

**Seçenek 2 — Tek satırlık kurulum:**
```powershell
irm https://raw.githubusercontent.com/tuakpina/Apple-Music-Rich-Presence/main/install.ps1 | iex
```

### Homebrew (macOS & Linux — Kaynaktan)
```sh
brew install --build-from-source ./packaging/homebrew/apple-music-rpc.rb
brew services start apple-music-rpc
```

---

## Kurulum Sonrası Kullanım

Kurulum bitince **Kontrol Merkezi Arayüzü** otomatik açılır (dilediğiniz zaman `apple-music-rpc ui` komutuyla veya macOS'ta **Apple Music RPC** uygulamasından / Windows Başlat Menüsü'nden tekrar açabilirsiniz):

```sh
apple-music-rpc ui
```

Arayüz üzerinden:
1. Discord Application ID'nizi girin (isterseniz **İkon İndir** ile Apple Music ikonunu alıp Developer Portal → App Icon'a yükleyin).
2. **Servisi Kur & Başlat** butonuna basın.
3. Animasyon temasını, şablonları, 2. butonu ve kapak ayarlarını seçip **Kaydet & Uygula** deyin.
4. **Arayüzü kapatsanız bile arka plan servisi sessizce çalışmaya devam eder.**

### Terminal Komutları (Opsiyonel)

```sh
# Kontrol Merkezi arayüzünü aç
apple-music-rpc ui

# Şu an çalan şarkıyı renkli kart, ilerleme çubuğu ve Discord durumu ile gör
apple-music-rpc now-playing
# (kısa yol: apple-music-rpc np)

# Dinleme istatistiklerini gör
apple-music-rpc stats

# İnteraktif terminal kurulum sihirbazı
apple-music-rpc setup

# Arka plan otomatik başlatma servisini yönet
apple-music-rpc service install
apple-music-rpc service status
apple-music-rpc service uninstall
```

---

## Özelleştirme (`config.toml`)

```sh
# Mevcut ayarları gör
apple-music-rpc config show

# İkinci butonu değiştir: songlink | artist | lyrics | none
apple-music-rpc config set --second-button songlink

# Duraklatıldıktan kaç saniye sonra Discord'dan temizlensin (0 = anında)
apple-music-rpc config set --pause-timeout 30

# Discord üye listesi görünümü: artist | track | name
apple-music-rpc config set --status-display artist

# Albüm yılı/türü veya explicit (🅴) rozetini aç/kapa
apple-music-rpc config set --show-album-metadata true --show-explicit-badge true

# Hareketli equalizer rozet teması: dynamic (şarkı rengine göre) | apple-logo | apple | neon | emerald | mono | none
apple-music-rpc config set --badge-theme dynamic

# Özel metin şablonları
apple-music-rpc config set --details-format "♫ {title}{explicit}" --state-format "{artist} • {duration}"

# Özel/yerel kapak önceliği ve yüklemesi (varsayılan: ikisi de true)
apple-music-rpc config set --prefer-local-artwork true --upload-local-artwork true
```
