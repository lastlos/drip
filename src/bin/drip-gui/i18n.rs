//! Arayüz çevirileri: İngilizce metin anahtardır, Türkçe ve Rusça karşılıkları tabloda.
//!
//! `t("Scan")` → seçili dildeki metin; tabloda olmayan (yol, program adı …) olduğu gibi döner, bu
//! yüzden yardımcı fonksiyonlar (düğme, başlık, açıklama …) gelen her metni `t`'den geçirebilir.
//! Değişken içeren metinler `{}` yer tutuculu şablondur: `tf("Scanning {}", &[&name])`.
//! Kütüphaneden gelen ayrıntılar (tarama gerekçeleri, kurulum adımları, terminal çıktısı) İngilizce kalır.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Tr,
    Ru,
}

static LANG: AtomicU8 = AtomicU8::new(0);

/// `language` ayarını uygular: en | tr | ru | auto (LC_ALL / LC_MESSAGES / LANG'den).
pub fn set(setting: &str) {
    let l = match setting {
        "en" => Lang::En,
        "tr" => Lang::Tr,
        "ru" => Lang::Ru,
        _ => from_env(),
    };
    LANG.store(l as u8, Ordering::Relaxed);
}

fn from_env() -> Lang {
    let v = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.is_empty())
        .unwrap_or_default();
    if v.starts_with("tr") {
        Lang::Tr
    } else if v.starts_with("ru") {
        Lang::Ru
    } else {
        Lang::En
    }
}

pub fn lang() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        1 => Lang::Tr,
        2 => Lang::Ru,
        _ => Lang::En,
    }
}

/// Seçili dildeki karşılık; tabloda yoksa metnin kendisi.
pub fn t(en: &str) -> &str {
    let l = lang();
    if l == Lang::En {
        return en;
    }
    match TABLE.get(en) {
        Some((tr, ru)) => if l == Lang::Tr { tr } else { ru },
        None => en,
    }
}

/// Şablonu çevirir, `{}` yer tutucularını sırayla doldurur.
pub fn tf(template: &str, args: &[&dyn std::fmt::Display]) -> String {
    let mut out = String::new();
    let mut parts = t(template).split("{}");
    if let Some(first) = parts.next() {
        out.push_str(first);
    }
    for (i, part) in parts.enumerate() {
        if let Some(a) = args.get(i) {
            out.push_str(&a.to_string());
        }
        out.push_str(part);
    }
    out
}

static TABLE: LazyLock<HashMap<&'static str, (&'static str, &'static str)>> =
    LazyLock::new(|| ROWS.iter().map(|(en, tr, ru)| (*en, (*tr, *ru))).collect());

/// (İngilizce, Türkçe, Rusça)
const ROWS: &[(&str, &str, &str)] = &[
    // pencere ve üst çubuk
    ("Close", "Kapat", "Закрыть"),
    ("Restore size", "Önceki boyut", "Восстановить размер"),
    ("Maximize", "Büyüt", "Развернуть"),
    ("Minimize", "Küçült", "Свернуть"),
    ("Scan & fix", "Tara ve onar", "Проверка"),
    ("Running", "Çalışanlar", "Запущенные"),
    ("Backups", "Yedekler", "Резервные копии"),
    ("Last run", "Son çalıştırma", "Последний запуск"),
    ("Settings", "Ayarlar", "Настройки"),
    ("Light theme", "Açık tema", "Светлая тема"),
    ("Dark theme", "Koyu tema", "Тёмная тема"),
    ("Hide terminal", "Terminali gizle", "Скрыть терминал"),
    ("Show terminal", "Terminali göster", "Показать терминал"),
    ("Installing", "Kuruluyor", "Установка"),
    ("Restoring", "Geri yükleniyor", "Восстановление"),
    // Running
    ("Running apps", "Çalışan uygulamalar", "Запущенные программы"),
    (
        "Every Windows program started through Wine or Proton is scanned automatically.",
        "Wine ya da Proton ile açılan her Windows programı otomatik taranır.",
        "Каждая Windows-программа, запущенная через Wine или Proton, проверяется автоматически.",
    ),
    ("Show Wine services", "Wine hizmetlerini göster", "Показать службы Wine"),
    ("No Windows programs running", "Çalışan Windows programı yok", "Нет запущенных Windows-программ"),
    (
        "Start a game or app through Steam, Lutris, Heroic, Bottles or plain Wine — it shows up here.",
        "Steam, Lutris, Heroic, Bottles ya da düz Wine ile bir oyun veya uygulama aç; burada görünür.",
        "Запустите игру или программу через Steam, Lutris, Heroic, Bottles или обычный Wine — она появится здесь.",
    ),
    ("prefix not found", "prefix bulunamadı", "префикс не найден"),
    ("system process", "sistem süreci", "системный процесс"),
    ("could not scan", "taranamadı", "не удалось проверить"),
    ("All good", "Sorun yok", "Всё в порядке"),
    ("Review & fix", "İncele ve onar", "Посмотреть и исправить"),
    ("{} required", "{} zorunlu", "обязательных: {}"),
    ("{} optional", "{} isteğe bağlı", "необязательных: {}"),
    ("Details", "Ayrıntılar", "Подробности"),
    // tarama
    ("Scan a Windows program", "Bir Windows programını tara", "Проверить Windows-программу"),
    (
        "DRIP reads the program's files without running it and finds the runtimes it needs.",
        "DRIP programı çalıştırmadan dosyalarını okur ve ihtiyaç duyduğu çalışma zamanlarını bulur.",
        "DRIP читает файлы программы, не запуская её, и находит нужные ей среды выполнения.",
    ),
    (
        "Path to a .exe, or the PID of a running program",
        ".exe yolu ya da çalışan programın PID'i",
        "Путь к .exe или PID запущенной программы",
    ),
    ("Scan", "Tara", "Проверить"),
    ("Browse…", "Gözat…", "Обзор…"),
    ("Choose the program to scan", "Taranacak programı seç", "Выберите программу"),
    ("Choose the prefix myself", "Prefix'i kendim seçeyim", "Выбрать префикс вручную"),
    ("Choose the Wine prefix", "Wine prefix'ini seç", "Выберите префикс Wine"),
    (
        "Detected automatically (Steam, Lutris, Heroic, Bottles)",
        "Kendiliğinden bulunur (Steam, Lutris, Heroic, Bottles)",
        "Определяется автоматически (Steam, Lutris, Heroic, Bottles)",
    ),
    ("Scan failed", "Tarama başarısız", "Проверка не удалась"),
    ("Scanning {}", "{} taranıyor", "Проверка: {}"),
    (
        "Checking imports, runtimes and bundled installers…",
        "İçe aktarmalar, çalışma zamanları ve oyunla gelen kurulumlar kontrol ediliyor…",
        "Проверяются импорты, среды выполнения и установщики из комплекта игры…",
    ),
    // sonuç
    ("Another job is running.", "Başka bir iş sürüyor.", "Выполняется другая задача."),
    ("The registry is backed up first.", "Önce registry yedeklenir.", "Сначала сохраняется копия реестра."),
    ("Scan another program", "Başka program tara", "Проверить другую программу"),
    ("Install 1 component", "1 bileşeni kur", "Установить 1 компонент"),
    ("Install {} components", "{} bileşeni kur", "Установить компоненты: {}"),
    ("{} has everything it needs", "{} için her şey tamam", "У {} есть всё необходимое"),
    ("Nothing to install in this prefix.", "Bu prefix'e kurulacak bir şey yok.", "В этот префикс нечего устанавливать."),
    ("required component missing", "zorunlu bileşen eksik", "обязательный компонент отсутствует"),
    ("required components missing", "zorunlu bileşen eksik", "обязательные компоненты отсутствуют"),
    ("optional component suggested", "isteğe bağlı bileşen öneriliyor", "рекомендуется необязательный компонент"),
    ("optional components suggested", "isteğe bağlı bileşen öneriliyor", "рекомендуются необязательные компоненты"),
    (
        "{} will most likely not start, or show a blank window, until it is installed.",
        "{} bu kurulana kadar büyük olasılıkla açılmaz ya da boş pencere gösterir.",
        "{}, скорее всего, не запустится или покажет пустое окно, пока он не будет установлен.",
    ),
    (
        "{} will most likely not start, or show a blank window, until they are installed.",
        "{} bunlar kurulana kadar büyük olasılıkla açılmaz ya da boş pencere gösterir.",
        "{}, скорее всего, не запустится или покажет пустое окно, пока они не будут установлены.",
    ),
    (
        "{} starts without them; some features may need them.",
        "{} bunlar olmadan da açılır; bazı özellikler bunlara ihtiyaç duyabilir.",
        "{} запускается и без них, но некоторым функциям они могут понадобиться.",
    ),
    (
        "{} starts without it; some features may need it.",
        "{} bu olmadan da açılır; bazı özellikler buna ihtiyaç duyabilir.",
        "{} запускается и без него, но некоторым функциям он может понадобиться.",
    ),
    ("Required", "Zorunlu", "Обязательно"),
    ("Optional", "İsteğe bağlı", "Необязательно"),
    ("Maybe", "Olası", "Возможно"),
    ("Problem", "Sorun", "Проблема"),
    ("Graphics layers", "Grafik katmanları", "Графические слои"),
    ("version unknown", "sürümü bilinmiyor", "версия неизвестна"),
    ("off — Wine's own", "kapalı — Wine'ın kendisi", "выключен — собственный Wine"),
    ("In use: {}", "Kullanılan: {}", "Используется: {}"),
    ("Incompatible", "Uyumsuz", "Несовместим"),
    ("Wine's own (turn off)", "Wine'ın kendisi (kapat)", "Собственный Wine (выключить)"),
    (
        "These translate Direct3D to Vulkan. If the game broke after an update or your graphics card is older, pick an older version, or Wine's own (slower, no Vulkan 1.3 needed). The old files are backed up.",
        "Bunlar Direct3D'yi Vulkan'a çevirir. Oyun bir güncellemeden sonra bozulduysa ya da ekran kartın eskiyse daha eski bir sürüm seç ya da Wine'ın kendisini (daha yavaş, Vulkan 1.3 gerekmez). Eski dosyalar yedeklenir.",
        "Они переводят Direct3D в Vulkan. Если игра сломалась после обновления или видеокарта старая, выберите более старую версию или собственный Wine (медленнее, Vulkan 1.3 не нужен). Старые файлы сохраняются.",
    ),
    ("Switch", "Değiştir", "Сменить"),
    ("Can't fix", "DRIP düzeltemez", "DRIP не исправит"),
    ("problem found", "sorun bulundu", "проблема найдена"),
    ("problems found", "sorun bulundu", "проблем найдено"),
    (
        "DRIP cannot fix this by itself; the card below says what to do.",
        "DRIP bunu kendisi düzeltemez; ne yapılacağı aşağıdaki kartta yazıyor.",
        "DRIP не может исправить это сам; что делать — написано в карточке ниже.",
    ),
    ("Program", "Program", "Программа"),
    ("Prefix", "Prefix", "Префикс"),
    ("Found via", "Nasıl bulundu", "Найден через"),
    ("Installs with", "Kurulumu yapan", "Установка через"),
    ("Inspected", "İncelenen", "Проверено"),
    ("{} PE files", "{} PE dosyası", "PE-файлов: {}"),
    ("Other findings ({})", "Diğer bulgular ({})", "Прочие находки ({})"),
    (
        "Nothing installable — a game file may be missing, or a newer Wine/Proton may be needed.",
        "Kurulabilecek bir şey yok: bir oyun dosyası eksik olabilir ya da daha yeni bir Wine/Proton gerekebilir.",
        "Установить нечего: возможно, не хватает файла игры или нужен более новый Wine/Proton.",
    ),
    ("Provided by Wine", "Wine'ın sağladıkları", "Предоставляется Wine"),
    ("System Wine", "Sistem Wine'ı", "Системный Wine"),
    // kurulum
    ("Installing {}", "{} kuruluyor", "Установка: {}"),
    (
        "WebView2 and .NET can take a few minutes. Keep the program closed meanwhile.",
        "WebView2 ve .NET birkaç dakika sürebilir. Bu sırada programı kapalı tut.",
        "WebView2 и .NET могут устанавливаться несколько минут. Пока не запускайте программу.",
    ),
    ("Installed", "Kuruldu", "Установлено"),
    (
        "The program should start now. A registry backup is kept under Backups.",
        "Program artık açılmalı. Registry yedeği Yedekler'de duruyor.",
        "Теперь программа должна запуститься. Копия реестра хранится в разделе «Резервные копии».",
    ),
    ("Installation failed", "Kurulum başarısız", "Установка не удалась"),
    (
        "Nothing is lost: the registry was backed up first. The terminal shows what went wrong.",
        "Hiçbir şey kaybolmadı: registry önceden yedeklendi. Neyin ters gittiğini terminal gösterir.",
        "Ничего не потеряно: реестр был сохранён заранее. Что пошло не так, видно в терминале.",
    ),
    ("Scanning again…", "Yeniden taranıyor…", "Повторная проверка…"),
    ("See results", "Sonuçları gör", "Посмотреть результаты"),
    // son çalıştırma
    ("Refresh", "Yenile", "Обновить"),
    ("No runs recorded yet", "Henüz kayıtlı çalıştırma yok", "Запусков пока нет"),
    ("Install what this run was missing", "Bu çalıştırmada eksik olanları kur", "Установить то, чего не хватило"),
    ("Log", "Log", "Лог"),
    ("Report", "Rapor", "Отчёт"),
    // yedekler
    (
        "The prefix registry is saved before every install. Restoring does not delete installed files.",
        "Her kurulumdan önce prefix'in registry'si kaydedilir. Geri yüklemek kurulan dosyaları silmez.",
        "Перед каждой установкой сохраняется реестр префикса. Восстановление не удаляет установленные файлы.",
    ),
    ("No backups yet", "Henüz yedek yok", "Резервных копий пока нет"),
    (
        "One is created automatically before each installation.",
        "Her kurulumdan önce kendiliğinden oluşturulur.",
        "Копия создаётся автоматически перед каждой установкой.",
    ),
    ("Restore", "Geri yükle", "Восстановить"),
    // ayarlar
    (
        "Saved to ~/.config/depfinder/config — the command-line tool uses the same file.",
        "~/.config/depfinder/config dosyasına kaydedilir; komut satırı aracı da aynı dosyayı kullanır.",
        "Сохраняется в ~/.config/depfinder/config — командная строка использует тот же файл.",
    ),
    (
        "A copy of the prefix registry is taken before every install.",
        "Her kurulumdan önce prefix registry'sinin bir kopyası alınır.",
        "Перед каждой установкой делается копия реестра префикса.",
    ),
    ("Backup folder", "Yedek klasörü", "Папка копий"),
    ("Choose the backup folder", "Yedek klasörünü seç", "Выберите папку для копий"),
    ("Keep per prefix", "Prefix başına", "На префикс"),
    (" backups", " yedek", " копий"),
    (
        "Older backups of the same prefix are deleted. Backups in the previous folder stay listed.",
        "Aynı prefix'in eski yedekleri silinir. Önceki klasördeki yedekler listede kalır.",
        "Старые копии того же префикса удаляются. Копии из прежней папки остаются в списке.",
    ),
    ("Downloads", "İndirmeler", "Загрузки"),
    (
        "Installers (WebView2, Wine Mono …) are cached so they are not downloaded twice.",
        "Kurulum dosyaları (WebView2, Wine Mono …) iki kez indirilmesin diye önbellekte tutulur.",
        "Установщики (WebView2, Wine Mono …) кэшируются, чтобы не скачивать их повторно.",
    ),
    ("Download cache", "İndirme önbelleği", "Кэш загрузок"),
    ("Choose the download cache folder", "İndirme önbelleği klasörünü seç", "Выберите папку кэша"),
    (
        "Scan newly started Windows programs automatically",
        "Yeni açılan Windows programlarını otomatik tara",
        "Автоматически проверять новые Windows-программы",
    ),
    ("Appearance", "Görünüm", "Внешний вид"),
    (
        "Dark theme (also the moon/sun button in the top bar)",
        "Koyu tema (üst çubuktaki ay/güneş düğmesi de değiştirir)",
        "Тёмная тема (также кнопка луны/солнца на верхней панели)",
    ),
    ("Language", "Dil", "Язык"),
    ("Automatic", "Otomatik", "Автоматически"),
    ("Save", "Kaydet", "Сохранить"),
    ("Saved to {}", "{} dosyasına kaydedildi", "Сохранено в {}"),
    ("Discard changes", "Değişiklikleri at", "Отменить изменения"),
    ("Reset to defaults", "Varsayılanlara dön", "Сбросить настройки"),
    ("Default", "Varsayılan", "По умолчанию"),
    ("default: {}", "varsayılan: {}", "по умолчанию: {}"),
    // terminal
    ("Terminal", "Terminal", "Терминал"),
    ("Wine debug output", "Wine hata ayıklama çıktısı", "Отладочный вывод Wine"),
    ("Nothing has run yet.", "Henüz bir şey çalışmadı.", "Пока ничего не запускалось."),
    // onay pencereleri
    ("Install plan", "Kurulum planı", "План установки"),
    (
        "Review what will be changed in this prefix.",
        "Bu prefix'te neyin değişeceğine bak.",
        "Проверьте, что изменится в этом префиксе.",
    ),
    ("Preparing the plan…", "Plan hazırlanıyor…", "Подготовка плана…"),
    ("Could not prepare a plan", "Plan hazırlanamadı", "Не удалось подготовить план"),
    ("Nothing left to install", "Kurulacak bir şey kalmadı", "Устанавливать больше нечего"),
    ("Everything selected is already present.", "Seçilenlerin hepsi zaten var.", "Всё выбранное уже установлено."),
    ("This Wine will update the prefix", "Bu Wine prefix'i güncelleyecek", "Этот Wine обновит префикс"),
    ("Programs are running in this prefix", "Bu prefix'te çalışan programlar var", "В этом префиксе запущены программы"),
    ("Close them before installing:\n{}", "Kurmadan önce bunları kapat:\n{}", "Закройте их перед установкой:\n{}"),
    (
        "The registry is backed up first; restore it any time from Backups.",
        "Önce registry yedeklenir; istediğin zaman Yedekler'den geri yükleyebilirsin.",
        "Сначала сохраняется копия реестра; её можно восстановить в разделе «Резервные копии».",
    ),
    ("Install", "Kur", "Установить"),
    ("Cancel", "İptal", "Отмена"),
    ("Restore backup", "Yedeği geri yükle", "Восстановить копию"),
    ("Backup  {}", "Yedek  {}", "Копия  {}"),
    ("Prefix  {}", "Prefix  {}", "Префикс  {}"),
    (
        "system.reg, user.reg and userdef.reg go back to the saved state.",
        "system.reg, user.reg ve userdef.reg kaydedilen hâline döner.",
        "system.reg, user.reg и userdef.reg возвращаются к сохранённому состоянию.",
    ),
    (
        "Installed files are kept. Refused while a program runs in the prefix.",
        "Kurulan dosyalar kalır. Prefix'te program çalışırken yapılmaz.",
        "Установленные файлы сохраняются. Не выполняется, пока в префиксе запущена программа.",
    ),
    ("Install from last run", "Son çalıştırmadan kur", "Установить по последнему запуску"),
    (
        "Everything the last `drip run` found missing is installed into that run's prefix.",
        "Son `drip run`'ın eksik bulduğu her şey o çalıştırmanın prefix'ine kurulur.",
        "Всё, чего не хватило при последнем `drip run`, устанавливается в префикс того запуска.",
    ),
    ("Prefix health", "Prefix sağlığı", "Здоровье префикса"),
    ("Check a prefix", "Bir prefix'i denetle", "Проверить префикс"),
    ("DRIP looks over a whole Wine prefix, no program needed: missing Wine parts, broken DLL overrides, services that never stop and libraries missing from Linux.", "DRIP, program seçmeden bütün bir Wine prefix'ini inceler: eksik Wine parçaları, bozuk DLL geçersiz kılmaları, hiç kapanmayan servisler ve Linux'ta eksik kütüphaneler.", "DRIP проверяет весь префикс Wine без выбора программы: недостающие части Wine, сломанные переопределения DLL, службы, которые не завершаются, и библиотеки, которых нет в Linux."),
    ("Path to a Wine prefix (the folder with drive_c)", "Wine prefix'inin yolu (drive_c'nin bulunduğu klasör)", "Путь к префиксу Wine (папка с drive_c)"),
    ("Check", "Denetle", "Проверить"),
    ("Check failed", "Denetim başarısız", "Проверка не удалась"),
    ("Known prefixes", "Bilinen prefix'ler", "Известные префиксы"),
    ("Prefixes DRIP has seen programs run in, and ~/.wine.", "DRIP'in içinde program çalışırken gördüğü prefix'ler ve ~/.wine.", "Префиксы, в которых DRIP видел запущенные программы, и ~/.wine."),
    ("Checking {}", "{} denetleniyor", "Проверка {}"),
    ("Wine parts, DLL overrides, services and Linux libraries…", "Wine parçaları, DLL geçersiz kılmaları, servisler ve Linux kütüphaneleri…", "Части Wine, переопределения DLL, службы и библиотеки Linux…"),
    ("Repair 1 item", "1 öğeyi onar", "Исправить 1 пункт"),
    ("Repair {} items", "{} öğeyi onar", "Исправить пунктов: {}"),
    ("Back up whole prefix", "Tüm prefix'i yedekle", "Сохранить весь префикс"),
    ("Saves every file of the prefix (as a .tar.zst) so it can be put back exactly. Large; at most 2 are kept per prefix.", "Prefix'in her dosyasını (.tar.zst olarak) saklar, böylece birebir geri konabilir. Büyüktür; prefix başına en fazla 2 tane tutulur.", "Сохраняет все файлы префикса (в .tar.zst), чтобы вернуть его точно как было. Занимает много места; хранится не более 2 на префикс."),
    ("Copy report", "Raporu kopyala", "Копировать отчёт"),
    ("Copied", "Kopyalandı", "Скопировано"),
    ("Copies a summary for a bug report (system, GPU, Wine, findings); home paths are hidden.", "Hata bildirimi için bir özet kopyalar (sistem, ekran kartı, Wine, bulgular); ev dizini yolları gizlenir.", "Копирует сводку для сообщения об ошибке (система, видеокарта, Wine, находки); пути домашней папки скрыты."),
    ("Check another prefix", "Başka bir prefix denetle", "Проверить другой префикс"),
    ("This prefix looks healthy", "Bu prefix sağlıklı görünüyor", "Префикс в порядке"),
    ("Nothing to repair.", "Onarılacak bir şey yok.", "Исправлять нечего."),
    ("item needs attention", "öğe ilgi bekliyor", "пункт требует внимания"),
    ("items need attention", "öğe ilgi bekliyor", "пунктов требуют внимания"),
    ("Programs in this prefix may fail to start until these are dealt with.", "Bunlar halledilene kadar bu prefix'teki programlar açılmayabilir.", "Пока это не исправлено, программы в этом префиксе могут не запускаться."),
    ("item worth a look", "öğeye göz atmaya değer", "пункт стоит проверить"),
    ("items worth a look", "öğeye göz atmaya değer", "пунктов стоит проверить"),
    ("Nothing here is known to stop programs from starting.", "Bunların programların açılmasını engellediği bilinmiyor.", "Ничто из этого заведомо не мешает запуску программ."),
    ("Check again", "Yeniden denetle", "Проверить снова"),
    ("Managed by a launcher (Steam/Proton, Lutris …): it sets DLL overrides and graphics layers when a game starts.", "Bir başlatıcı yönetiyor (Steam/Proton, Lutris …): DLL geçersiz kılmalarını ve grafik katmanlarını oyun açılırken kendisi ayarlar.", "Управляется лаунчером (Steam/Proton, Lutris …): он сам задаёт переопределения DLL и графические слои при запуске игры."),
    ("The last job failed", "Son iş başarısız oldu", "Последняя задача не удалась"),
    ("Nothing is lost: a backup was taken first. The terminal shows what went wrong.", "Hiçbir şey kaybolmadı: önce yedek alındı. Neyin ters gittiğini terminal gösterir.", "Ничего не потеряно: сначала была сделана резервная копия. Что пошло не так, видно в терминале."),
    ("Backing up", "Yedekleniyor", "Резервное копирование"),
    ("Whole prefix", "Tüm prefix", "Весь префикс"),
    ("The whole prefix is backed up first (every file); restore it any time from Backups.", "Önce tüm prefix yedeklenir (her dosya); Yedekler'den istediğin zaman geri alabilirsin.", "Сначала сохраняется весь префикс (все файлы); восстановить можно в любой момент в разделе «Резервные копии»."),
    ("Back up the whole prefix instead (slower, needs as much free space as the prefix)", "Bunun yerine tüm prefix'i yedekle (daha yavaş, prefix kadar boş alan gerekir)", "Вместо этого сохранить весь префикс (медленнее, нужно столько же свободного места, сколько занимает префикс)"),
    ("The whole prefix goes back to the saved state. Everything written into it since then is undone, including game saves stored inside the prefix.", "Tüm prefix kaydedilmiş hâline döner. O zamandan beri içine yazılan her şey geri alınır; prefix'in içinde duran oyun kayıtları da.", "Весь префикс вернётся к сохранённому состоянию. Всё, что было записано с тех пор, будет отменено, включая сохранения игр внутри префикса."),
    ("The current prefix is not deleted: it is moved next to it (.<name>.drip-old-<time>).", "Mevcut prefix silinmez: yanına taşınır (.<ad>.drip-old-<zaman>).", "Текущий префикс не удаляется: он перемещается рядом (.<имя>.drip-old-<время>)."),
    ("Report of the last program DRIP started or watched.", "DRIP'in başlattığı ya da izlediği son programın raporu.", "Отчёт о последней программе, которую DRIP запустил или отслеживал."),
    ("Scan a program and press Run and watch, or launch a Steam game with `drip run -- %command%`.", "Bir programı tarayıp Çalıştır ve izle'ye bas ya da bir Steam oyununu `drip run -- %command%` ile başlat.", "Просканируйте программу и нажмите «Запустить и следить» или запустите игру Steam с `drip run -- %command%`."),
    ("Run and watch", "Çalıştır ve izle", "Запустить и следить"),
    ("Starts the program with its own prefix and Wine. When it closes, DRIP shows what was missing or why it crashed.", "Programı kendi prefix'i ve Wine'ıyla başlatır. Kapanınca neyin eksik olduğunu ya da neden çöktüğünü gösterir.", "Запускает программу с её префиксом и Wine. После закрытия DRIP покажет, чего не хватало или почему она упала."),
    ("Could not start the program", "Program başlatılamadı", "Не удалось запустить программу"),
    ("{} is running", "{} çalışıyor", "{} работает"),
    ("Use the program until the problem appears, then close it. The report opens here.", "Sorun ortaya çıkana kadar programı kullan, sonra kapat. Rapor burada açılır.", "Пользуйтесь программой, пока не появится проблема, затем закройте её. Отчёт откроется здесь."),
    ("Reading what happened…", "Olanlar inceleniyor…", "Разбираем, что произошло…"),
    ("Watching", "İzleniyor", "Отслеживание"),
    ("Force quit", "Zorla kapat", "Завершить принудительно"),
    ("Ends the program if it hangs; unsaved progress in it is lost.", "Donduysa programı sonlandırır; kaydedilmemiş ilerleme kaybolur.", "Завершает зависшую программу; несохранённые данные будут потеряны."),
    ("Run again", "Yeniden çalıştır", "Запустить снова"),
    ("Back to scan", "Taramaya dön", "Назад к проверке"),
    ("DRIP saw no problem in {}", "DRIP {} için bir sorun görmedi", "DRIP не нашёл проблем в {}"),
    ("What happened in {}", "{} çalışırken olanlar", "Что произошло в {}"),
    ("It closed normally and nothing was missing.", "Normal kapandı ve hiçbir şey eksik değildi.", "Программа закрылась нормально, всё необходимое было на месте."),
    ("It closed with code {}, but nothing it printed explains why.", "{} koduyla kapandı ama yazdığı hiçbir şey nedenini açıklamıyor.", "Программа закрылась с кодом {}, но её вывод не объясняет причину."),
    ("The program closed with code {}.", "Program {} koduyla kapandı.", "Программа закрылась с кодом {}."),
    ("Already installed", "Zaten kurulu", "Уже установлено"),
    ("Missing", "Eksik", "Отсутствует"),
    ("Error dialogs it showed", "Gösterdiği hata pencereleri", "Показанные окна с ошибками"),
    ("Missing files the program should bring itself", "Programın kendisiyle gelmesi gereken eksik dosyalar", "Отсутствующие файлы, которые должны поставляться с программой"),
    ("Note", "Not", "Примечание"),
    ("Start the program?", "Program başlatılsın mı?", "Запустить программу?"),
    ("Start", "Başlat", "Запустить"),
    ("Start this game from Steam", "Bu oyunu Steam'den başlat", "Запустите эту игру из Steam"),
    ("Steam has to start its own games. In the game's Properties, write this under Launch options, then start the game. The report appears on the Last run page.", "Steam oyunlarını Steam'in başlatması gerekir. Oyunun Özellikler penceresinde Başlatma Seçenekleri'ne bunu yaz, sonra oyunu başlat. Rapor Son çalıştırma sayfasında görünür.", "Игры Steam должен запускать сам Steam. В свойствах игры впишите это в параметры запуска и запустите игру. Отчёт появится на странице последнего запуска."),
    ("Copy", "Kopyala", "Копировать"),
    ("Updates", "Güncellemeler", "Обновления"),
    ("DRIP {}. New versions are only announced, never installed by themselves.", "DRIP {}. Yeni sürümler yalnızca haber verilir, kendiliğinden kurulmaz.", "DRIP {}. О новых версиях только сообщается, сами они не устанавливаются."),
    ("Ask GitHub once a day whether a new version is out", "Yeni sürüm çıktı mı diye günde bir kez GitHub'a sor", "Раз в день проверять на GitHub, вышла ли новая версия"),
    ("Check now", "Şimdi denetle", "Проверить сейчас"),
    ("DRIP is up to date.", "DRIP güncel.", "Установлена последняя версия DRIP."),
    ("DRIP {} is out — see what's new", "DRIP {} çıktı — yeniliklere bak", "Вышла DRIP {} — что нового"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_match_and_keys_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for (en, tr, ru) in ROWS {
            assert!(seen.insert(*en), "duplicate key: {en}");
            let n = en.matches("{}").count();
            assert_eq!(tr.matches("{}").count(), n, "{en} → {tr}");
            assert_eq!(ru.matches("{}").count(), n, "{en} → {ru}");
        }
    }

    #[test]
    fn lookup_and_template() {
        set("tr");
        assert_eq!(t("Scan"), "Tara");
        assert_eq!(t("/some/path"), "/some/path");
        assert_eq!(tf("Scanning {}", &[&"game.exe"]), "game.exe taranıyor");
        set("ru");
        assert_eq!(tf("{} PE files", &[&3]), "PE-файлов: 3");
        set("en");
        assert_eq!(tf("Install {} components", &[&2]), "Install 2 components");
    }
}
