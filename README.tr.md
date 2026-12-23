<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/drip-wordmark-dark.png">
    <img src="assets/drip-wordmark.png" alt="DRIP" height="96">
  </picture>
</p>

<p align="center"><b>DRIP Repairs Incomplete Prefixes</b></p>

<p align="center">
  <a href="README.md">English</a> · <b>Türkçe</b> · <a href="README.ru.md">Русский</a>
</p>

Wine ya da Proton altında açılan bir Windows oyunu veya uygulaması siyah ekranda kalır, boş bir pencere açar ya da hata verir. Sebep çoğu zaman eksik bir çalışma zamanıdır: WebView2, Visual C++, .NET, d3dx9 gibi.

DRIP eksik olanı bulur. Programı çalıştırmadan dosyalarını okur ya da çalışırken hata çıktısını izler. Programın Wine prefix'ini ve o prefix'i oluşturan Wine/Proton kurulumunu da bulur. Planı sen onaylarsın, DRIP eksikleri aynı kurulumla yükler.

<p align="center"><img src="docs/screenshots/results.png" alt="Tarama sonucu: bir zorunlu bileşen eksik" width="760"></p>

## Özellikler

- **Statik tarama.** DRIP programı çalıştırmadan dosyalarını okur. İçe aktarma tablolarına (gecikmeli yüklenen DLL'ler dahil) bakar ve bunları prefix'in gerçekte sağladıklarıyla karşılaştırır. Ayrıca şunları tespit eder:
  - .NET Framework ve .NET Core
  - WebView2 (statik bağlanmış yükleyiciler dahil)
  - XNA
  - Unity eklentileri
  - oyunla gelen kurulum dosyaları
- **Ayar sorunları da taranır.** Wine Gecko (web sayfası/HTML yardım gösteren programlar), bozuk DLL override'ları (kurulu ama Wine'ın yok saydığı runtime ya da kapatılmış DLL), programın istediğinden eski Windows sürümü ve ekran kartının çalıştıramadığı DXVK / vkd3d-proton sürümü. DRIP'in düzeltemeyeceği sorunlar (32-bit prefix'te 64-bit program, Vulkan sürücüsü eksik, kartın sağlayamadığı Direct3D özellik seviyesi, oyunun güçlü kart yerine dahili/yazılım GPU'da açılması, işlemcide olmayan AVX/AVX2 komutu yüzünden çökme, Wine altında hiç çalışmayan ya da yalnızca Proton'da çalışan anti-cheat, programın gereken DLL'i oyunun başka bir klasöründeyken yanlış çalışma dizininden başlatılması) da ne yapılacağıyla listede gösterilir.
- **Grafik katmanları.** DXVK (Direct3D 8–11) ve vkd3d-proton (Direct3D 12) Direct3D'yi Vulkan'a çevirir. Bir güncelleme oyunu ekran kartında bozduysa `drip graphics` (ya da uygulama) eski bir sürüme geçer ya da katmanı kapatıp Wine'ın kendi Direct3D'sini kullandırır (daha yavaş ama Vulkan 1.3 gerekmez). Düz Wine'da `system32`'ye, bu dosyaları her açılışta yenileyen başlatıcılarda (Steam, Lutris …) oyunun yanına kurulur; eski dosyalar yedeklenir. Örnek: `drip graphics oyun.exe --dxvk 1.10.3`, `--vkd3d 2.8`, `--dxvk wine`.
- **Log analizi.** DRIP, Wine/Proton logundaki şu izleri bileşenlere çevirir:
  - `not found` DLL'ler
  - uygulanmamış fonksiyonlar
  - hata pencerelerinin metni
  - Wine'ın kendisinin bildirdiği Linux eksikleri: GStreamer eklentileri (video), `ntlm_auth`, GnuTLS, 32-bit Vulkan … dağıtımına göre kurulacak paket adıyla
  - ekran kartını reddeden oyun: DRIP başka bir üretici bildiren ya da PRIME dizüstünde doğru kartı seçen bir `dxvk.conf` yazar
- **Prefix sağlığı.** `drip check` (ya da uygulamada **Prefix health**) program seçmeden bütün bir prefix'i inceler: prefix'ten eski Wine, eksik Wine Mono/Gecko, bozuk override'lar, Wine'ın kapanmasını engelleyen EdgeUpdate servisi, bozuk WebView2, az disk alanı ve prefix'in ihtiyaç duyduğu Linux kütüphaneleri. Bir kurucu bir DLL'i daha eski sürümüyle değiştirirse DRIP yenisini geri koyar.
- **Hata bildirimi.** `drip bugreport` (ya da uygulamada **Copy report**) sistemin, ekran kartı sürücüsünün, Wine'ın ve bulguların Markdown özetini çıkarır; ev dizini yolları gizlenir.
- **Yeni sürüm bildirimi.** Uygulama günde bir kez GitHub'a yeni sürüm çıkıp çıkmadığını sorar ve haber verir. Kendiliğinden bir şey kurmaz, senin hakkında bilgi göndermez; Ayarlar'dan kapatılabilir.
- **Çalıştırma sarmalayıcısı.** `drip run -- %command%`, Steam, Lutris ya da Heroic'ten açılan oyunu izler ve oyun kapanınca neyin eksik olduğunu bildirir.
- **Çalıştır ve izle.** Taramadan sonra **Çalıştır ve izle**'ye bas (ya da `drip launch oyun.exe`): DRIP programı kendi prefix'i ve Wine'ıyla başlatır; kapanınca neyin eksik olduğunu, hangi hata pencerelerinin çıktığını ve hangi dosyada çöktüğünü (grafik katmanı, .NET, video, ses, bir mod, oyunun kendisi …) ne deneyebileceğinle birlikte gösterir.
- **Doğru Wine.** Kurulum her zaman prefix'i oluşturan Wine/Proton ile yapılır. DRIP bunu şuralardan okur:
  - Proton `config_info` (Steam ve umu)
  - Bottles
  - Heroic
  - Lutris
- **Güvenli.** DRIP planı gösterir ve bir şeyi değiştirmeden önce onay ister. Her kurulumdan önce registry'yi yedekler; tek tıkla geri alabilirsin. Büyük değişikliklerden önce istersen bütün prefix'i yedekleyebilirsin.
- **Çalışan uygulamalar.** Wine ile açılan her Windows programı otomatik taranır.
- **WebView2.** DRIP, Wine sürümüne uyan WebView2 sürümünü seçer ve profili asla eski bir sürüme düşürmez. Sürüm düşerse WebView2 uygulamanın kayıtlı verisini siler.

| | |
|---|---|
| ![Tarama](docs/screenshots/scan.png) | ![Kurulum planı](docs/screenshots/install-plan.png) |
| ![Koyu tema](docs/screenshots/results-dark.png) | ![Ayarlar](docs/screenshots/settings.png) |

## Kurulum

### AppImage (önerilen)

1. [Sürümler sayfasından](https://github.com/lastlos/drip/releases) `DRIP-<sürüm>-x86_64.AppImage` dosyasını indir.
2. Çalıştırılabilir yapıp başlat:

   ```sh
   chmod +x DRIP-*-x86_64.AppImage
   ./DRIP-*-x86_64.AppImage                 # uygulamayı açar
   ./DRIP-*-x86_64.AppImage scan oyun.exe   # argümanla `drip` komutu gibi çalışır
   ```

`drip` komutunu terminalde kullanmak için bağlantı oluştur:

```sh
mkdir -p ~/.local/bin
ln -s "$PWD/DRIP-0.2.0-x86_64.AppImage" ~/.local/bin/drip
```

> AppImage'lar FUSE 2 ister. Dosya açılmazsa `libfuse2` (Debian/Ubuntu) ya da `fuse2` (Arch/Fedora) paketini kur. FUSE olmadan da çalıştırabilirsin: `./DRIP-*.AppImage --appimage-extract-and-run`.

### Arch Linux

DRIP henüz AUR'da yok. O zamana kadar paketi bu depodaki tariften derleyebilirsin:

```sh
git clone https://github.com/lastlos/drip.git
cd drip/packaging/aur
makepkg -si
```

### Kaynaktan derleme

Rust 1.88 veya daha yenisi gerekir.

```sh
git clone https://github.com/lastlos/drip.git
cd drip
cargo build --release --features gui
install -Dm755 target/release/drip     ~/.local/bin/drip
install -Dm755 target/release/drip-gui ~/.local/bin/drip-gui   # ikisi aynı klasörde olmalı
```

AppImage'ı kendin üretmek için [appimagetool](https://github.com/AppImage/appimagetool)'u `PATH`'e koyup `packaging/build-appimage.sh` betiğini çalıştır. Dosya `dist/` altına yazılır.

### Gereken diğer paketler

| Paket | Ne için |
|---|---|
| `wine` (ya da Steam, Lutris, Heroic veya Bottles üzerinden Proton) | kurulum programlarını çalıştırmak |
| `winetricks` | çoğu bileşen (Visual C++, DirectX, .NET …) |
| `protontricks` | Steam (Proton) prefix'lerine kurulum |
| `zenity` | uygulamadaki *Browse…* dosya seçme pencereleri |
| `notify-send` (libnotify) | terminal açık değilken `drip run` bildirimleri |

WebView2 ve Wine Mono için winetricks gerekmez; DRIP bunları kendisi indirir ve önbellekte tutar.

## Uygulamanın kullanımı

1. **Scan & fix** sayfasını aç. Oyunun `.exe` yolunu ya da çalışan programın PID'ini yaz, **Scan**'e bas.
2. DRIP prefix'i kendisi bulur. Emin olamazsa durur ve sorar. Prefix'i her zaman **Choose the prefix myself** ile kendin de seçebilirsin.
3. Sonuca bak: **Required** bileşenler olmadan program açılmaz, **Optional** olanlar yalnızca bazı özellikler için gerekir.
4. **Install**'a bas. DRIP planı gösterir, registry'yi yedekler, bileşenleri kurar ve sonucu doğrular.

Diğer sayfalar:
- **Prefix health:** bir prefix seç (ya da DRIP'in içinde program çalışırken gördüklerinden birini) ve bütün olarak denetle. Seçtiğin öğeleri onar, bütün prefix'i yedekle ya da hata bildirimi için rapor kopyala.
- **Running:** şu anda çalışan Windows programları, her biri otomatik taranır.
- **Backups:** registry ve tüm prefix yedekleri; buradan geri yüklenebilir.
- **Last run:** **Çalıştır ve izle** ya da `drip run` ile açılan son programın raporu.
- **Settings:** yedek klasörü, saklanacak yedek sayısı, indirme önbelleği, otomatik tarama, koyu tema.

Üst çubuktaki terminal düğmesi, kurulumun çıktısını olduğu gibi gösterir.

Arayüz İngilizce, Türkçe ve Rusça. Sistem dilini izler; **Settings → Language** (Ayarlar → Dil) ya da `drip config language tr` ile değiştirebilirsin. Tarama ayrıntıları ve kurulum çıktısı İngilizce kalır.

## Komut satırı

| Komut | Ne yapar |
|---|---|
| `drip ps` | Çalışan Wine süreçlerini prefix'i, Wine/Proton kurulumu ve Steam AppID'siyle listeler |
| `drip scan oyun.exe` / `drip scan <PID>` | Programı çalıştırmadan inceler |
| `drip log steam-123.log` | Wine/Proton logunu eksik bileşen listesine çevirir (`-` stdin'den okur) |
| `drip run -- <komut>` | Programı başlatır, hata çıktısını izler, rapor yazar (`--cpus 4` oyuna daha az çekirdek gösterir; yalnızca Proton) |
| `drip launch oyun.exe` | Programı kendi prefix'i ve Wine'ıyla başlatır, `drip run` gibi izler (`-- <argümanlar>` programa geçer; Steam oyunlarında başlatma seçeneği olarak `drip run` gerekir) |
| `drip check ~/pfx` | Bütün prefix'i programsız denetler (`--fix` düzeltebildiğini düzeltir) |
| `drip bugreport oyun.exe` | Hata bildirimi için Markdown özet yazar (`--prefix ~/pfx` prefix için, `--last` son çalıştırma için) |
| `drip fix oyun.exe` | Eksikleri gösterir, onay alır, registry'yi yedekler, kurar ve doğrular |
| `drip fix --last` | Son `drip run`'da bulunan eksikleri kurar |
| `drip fix -c webview2 --prefix ~/pfx` | Tek bir bileşeni kurar (`drip fix --list` hepsini listeler) |
| `drip restore --prefix ~/pfx` | Registry'yi son `fix` öncesine döndürür (`--list` tüm yedekler) |
| `drip backup --prefix ~/pfx` | Prefix'in registry'sini elle yedekler (`--full` prefix'in tüm dosyalarını yedekler) |
| `drip config [ANAHTAR [DEĞER]]` | Ayarları gösterir ya da değiştirir (uygulamayla aynı dosya) |

### Başlatıcılarla kullanım

`drip run`, programın hata çıktısını geçirir ve çıkış kodunu aynen döndürür. Varsayılan olarak `WINEDEBUG=fixme-all,+msgbox,+loaddll` ayarlar; böylece hata pencerelerinin metni ve yüklenen DLL'lerin listesi de loga düşer (liste yalnızca loga yazılır, terminale değil).

| Başlatıcı | Ayar |
|---|---|
| Steam | Oyun → Özellikler → Başlatma seçenekleri: `drip run -- %command%` |
| Lutris | Yapılandır → Sistem seçenekleri → Komut öneki: `drip run --` |
| Heroic | Oyun ayarları → Gelişmiş → Sarmalayıcı komutu: `drip`, argümanlar: `run --` |
| Düz Wine | `drip run -- wine oyun.exe` |

Oyun kapandıktan sonra `drip fix --last` çalıştır ya da uygulamada **Last run** sayfasını aç.

### DRIP prefix'i nasıl bulur?

Başlatıcıya özel bir ayar gerekmeden her Wine ortamıyla çalışır:

1. `.exe` bir prefix'in içindedir (`drive_c/...`).
2. Oyun bir Steam kütüphanesindedir: `compatdata/<appid>/pfx`.
3. Program **çalışırken görülmüştür**. DRIP çalışan bir Windows programını her gördüğünde (Running sayfası, `drip ps` ya da `drip run`), o `.exe`'yi hangi prefix'in ve hangi Wine'ın çalıştırdığını hatırlar. Oyunu herhangi bir başlatıcıdan ya da düz `wine` ile bir kez aç, DRIP prefix'ini bundan sonra bilir.
4. Lutris oyun ayarları, `WINEPREFIX` ve son olarak `~/.wine`.

Prefix'i her zaman kendin de seçebilirsin (`--prefix` ya da uygulamada **Choose the prefix myself**).

### Kurulumda hangi Wine kullanılır?

Prefix'i oluşturan Wine/Proton, şu sırayla seçilir:

1. `--wine`, PID verildiyse o sürecin Wine'ı ya da programı o prefix'te çalışırken görülen Wine
2. Steam prefix'leri (`compatdata/<appid>/pfx`) için `protontricks <appid>`
3. Başlatıcının kaydettiği kurulum: Proton `config_info` (Steam, umu), Bottles `bottle.yml`, Heroic ve Lutris oyun ayarları
4. `PATH`'teki `wine`

`.exe`'nin konumu ile `WINEPREFIX` farklı prefix'leri gösteriyorsa DRIP durur ve `--prefix` ister.

## Güvenlik

- Onay vermeden hiçbir şey değişmez (komut satırında `-y` soruyu atlar).
- Kurulumdan önce DRIP `system.reg`, `user.reg` ve `userdef.reg` dosyalarını `~/.local/state/depfinder/yedekler/` altına kopyalar. `restore` registry'yi geri getirir ama kurulan dosyaları silmez.
- `--full-backup` (`fix`, `check`, `graphics` için) ya da `drip backup --full` bunun yerine bütün prefix'i `.tar.zst` olarak saklar (prefix başına en çok 2). Geri yüklenince prefix birebir eski hâline döner; mevcut prefix silinmez, yanına `.<ad>.drip-old-<zaman>` olarak taşınır.
- Prefix'te çalışan bir program varsa `fix` uyarır, `restore` hiç çalışmaz.

## Dosyalar

| Yol | İçerik |
|---|---|
| `~/.config/depfinder/config` | ayarlar |
| `~/.local/state/depfinder/yedekler/` | registry yedekleri |
| `~/.local/state/depfinder/runs/` | `drip run` logları ve raporları |
| `~/.local/state/depfinder/seen` | hangi programın hangi prefix'te çalışırken görüldüğü |
| `~/.cache/depfinder/downloads/` | indirilen kurulum dosyaları |

## Lisans

[MIT](LICENSE)
