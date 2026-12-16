# ADR-0036: Ask panelinin varsayılan modeli makinedeki Claude Code'dur

- **Durum:** Kabul edildi
- **Tarih:** 2026-12-15
- **Karar verenler:** Kamil

## Bağlam

ADR-0035 Ask panelinin ilk sağlayıcısını Claude API olarak belirledi ve "Claude Code'u arka planda çalıştırmak"
seçeneğini reddetti (yalnızca Claude'a özgü, Claude Code kurulu olmalı). Panel yazıldıktan sonra görüldü ki bu,
Kamil'in beklediği şey değil: Claude API, mevcut Claude aboneliğinden ayrı, kullanıma göre ücretlendirilir. İstenen,
VS Code eklentisinin yaptığı gibi panelin makinede zaten kurulu ve giriş yapılmış Claude'u kullanmasıdır.

VS Code eklentisi kendi içinde bir model çalıştırmaz: Claude Code CLI'ını alt süreç olarak başlatır, onunla
stdin / stdout üzerinden JSON satırlarıyla konuşur ve cevabı kendi panelinde gösterir. Hesap, Claude Code'un
girişidir.

## Karar

1. **Varsayılan sağlayıcı `claude-code`'dur.** Panel soruyu, makinedeki `claude`'u alt süreç olarak başlatıp sorar
   (`claude -p --output-format stream-json`), cevabı ve araç çağrılarını akıştan okuyup panele yazar. API anahtarı
   yoktur; hangi hesapla giriş yapıldıysa o kullanılır. Claude API sağlayıcısı (ADR-0035) seçilebilir kalır.
2. **Claude Code yalnızca Quarry'nin araçlarını görür.** Başlatılırken: yerleşik araçların hiçbiri verilmez
   (`--tools ""`: kabuk, dosya, web yok), kullanıcının diğer MCP server'ları yüklenmez (`--strict-mcp-config`),
   kullanıcı / proje ayarları, hook'lar ve izinler okunmaz (`--setting-sources ""`), izin sorulamaz
   (`--permission-mode dontAsk`), boş bir dizinde ve oturum kaydı tutmadan çalışır. Tek MCP server `quarry-mcp`'dir
   (ADR-0034). Claude Code başlarken araç listesini bildirmezse, listede Quarry'ninkilerden başka bir araç ya da
   birden fazla MCP server varsa süreç bir araç kullanamadan öldürülür (fail closed). Soru o anda gönderilmiş
   olabilir; engellenen, aracın çalışmasıdır. Uygulamanın kendi veri dizininde boş bir klasörde çalışır.
3. **Araçları uygulamanın kendisi sunar, yalnızca sekmenin bağlantısı için.** Panel her soru için yalnızca bu
   kullanıcının girebildiği (0700) rastgele adlı bir dizinde bir Unix soketi açar ve MCP araçlarını o soketten,
   uygulamanın içinden sunar. Claude Code'a verilen MCP server `quarry-mcp --connect <soket>`'tir: stdin / stdout'u
   sokete bağlayan bir borudur; workspace'i de keychain'i de okumaz. Server başka hiçbir bağlantıyı listelemez ve
   kullanmaz. ADR-0034'ün bütün kontrolleri (seviye, mühürlü izin, zorunlu read-only, sunucu dosyası / parola
   katalogu reddi) aynı `mcp::Tools` kodunda, aynen geçerlidir; `schema` seviyesinde `run_query` izin listesine de
   konmaz. Böylece keychain'i yalnızca uygulama okur (macOS ikinci bir program için tekrar tekrar parola sormaz),
   oturumlar, History ("Ask" kaynağı) ve Stop uygulamanın kendisinindir.
4. **Ortamdaki anahtar ve adres kullanılmaz.** Süreç `ANTHROPIC_*`, `CLAUDE*`, `OTEL_*` ve `NODE_OPTIONS`
   değişkenleri olmadan başlatılır: anahtar API ücreti demektir; başka bir backend (Bedrock / Vertex), adres, hesap
   ya da telemetri hedefi verinin panelin göstermediği bir yere gitmesi demektir. Sonuç: `CLAUDE_CONFIG_DIR` ile
   özel dizin kullanan bir kurulum panelden çalışmaz.
5. **ADR-0035'in sağlayıcı kuralları sürer.** Hedef `claude-code` olarak audit log'a yazılır (AI erişimi açık
   bağlantı varken sağlayıcı değişince), korumalı bağlantıda ilk kullanım bağlantı adı yazılarak onaylanır, panel
   verinin gittiği yeri her zaman gösterir. Araç çağrısı sınırı (cevap başına 30) burada da uygulanır.

## Değerlendirilen alternatifler

- **Yalnızca Claude API (ADR-0035'teki hâl):** abonelikten ayrı ücret. Varsayılan olmaktan çıktı, seçenek olarak
  kaldı.
- **Claude Agent SDK'yı uygulamaya gömmek:** aynı CLI'ı sarar, Node bağımlılığı getirir. Alt süreci doğrudan
  başlatmak daha az kod.
- **Aboneliğin OAuth token'ını okuyup API'yi doğrudan çağırmak:** Claude Code'un kimlik bilgisine dokunmak demek;
  desteklenen bir yol değil. Reddedildi.
- **Araçları Rust döngüsünde tutup Claude Code'a yalnızca metin sormak:** Claude Code araç döngüsünü kendi yürütür;
  MCP server zaten aynı fonksiyonları çağırdığı için ikinci bir köprü gereksiz.

## Sonuçlar

- Olumlu: API anahtarı ve API ücreti yok; panel mevcut Claude hesabıyla çalışır; güvenlik kuralları hâlâ tek yerde
  (MCP araçları).
- Olumsuz / kabul edilen riskler:
  - Makinede Claude Code kurulu ve giriş yapılmış olmalı; yoksa panel bunu söyler. `claude`, PATH'te ve
    kurulumların bilinen dizinlerinde aranır.
  - Verinin nereye gittiğine Claude Code karar verir (hesabı, kurum yönetimli ayarları). Quarry adresi mühürleyemez;
    hedef "Claude Code" olarak gösterilir ve kaydedilir.
  - Quarry, PATH'te bulduğu `claude` adlı programı çalıştırır; PATH'i değiştirebilen bir program araya girebilir
    (aynı kullanıcıyla çalışan program zaten ADR-0034'ün kapsam dışı bıraktığı tehdittir).
  - `quarry-mcp` uygulamanın yanında durmalıdır. Geliştirmede `cargo build --bin quarry-mcp` gerekir; `.app`
    paketine eklenmesi (ADR-0034'teki takip) bu yol için de şart.
  - Windows'ta bu sağlayıcı henüz çalışmaz (Unix soketi); panel bunu söyler, Claude API seçilebilir.
  - Sürüm bağımlılığı: bayraklar ve akış biçimi Claude Code 2.1.347 ile denendi; bayrakları tanımayan bir sürümde
    araç listesi kontrolü süreci durdurur.
  - **Claude Code hedefi mühürsüzdür.** API anahtarı olmadığı için `ask.json` silinir ya da elle `claude-code`
    yapılırsa, korumasız bağlantılar audit kaydı olmadan Claude Code'a gider (varsayılan da budur: ilk kullanımda
    kayıt gerekmez). Korumalı bağlantılar yine ad yazılarak onay ister. Kabul edildi: AI izni zaten Claude Code
    için verilmişti (ADR-0034) ve kurulumdan sonra ek adım istenmemesi tercih edildi.
  - Araç çağrısı sınırı akıştan sayılır: 31. çağrı görüldüğünde çalışmaya başlamış olabilir (salt okunur). Süre
    sınırı yok; takılan bir Claude Code'u Stop durdurur.
  - Veritabanı adı ve bağlantı kimliği alt sürecin argümanlarında görünür (`ps`).
- Takip edilmesi gerekenler: `quarry-mcp`'nin pakete eklenmesi; native uygulamada gerçek bir bağlantıyla deneme;
  Windows için named pipe taşıması ve `claude.cmd` kurulumları.

## Not (2026-12-16)

İlk hâlde `quarry-mcp`, panel için de keychain'i kendisi okuyordu (bağlantı `QUARRY_MCP_CONNECTION` ile
veriliyordu). Native denemede macOS her soruda, öğe başına keychain parolası sordu ve imzasız geliştirme
derlemesinde "Her Zaman İzin Ver" kalıcı olmadı. Bu yüzden 3. madde yukarıdaki hâle getirildi: araçlar uygulamadan
sunulur, `quarry-mcp` boru olur. Aynı değişiklikle Stop çalışan sorguyu iptal eder ve sorgu History'ye yazılır
(önceki hâlde ikisi de eksikti).

İnceleme (db-safety-reviewer) sonrası: cevap nasıl biterse bitsin (Stop, hata, araç sınırı) önce Claude Code
öldürülür ve soket kapanır, sonra çalışan sorgu iptal edilir; `quarry-mcp` tanımadığı argümanla tam sunucuya
düşmez. Kabul edilen: oturum bağlantı başına ortak olduğu için bir sekmede biten cevap, aynı bağlantıdaki başka bir
sekmenin Ask sorgusunu da iptal edebilir (okuma iptal olur; konsol oturumları etkilenmez). Stop sırasında çalışan
sorgunun History'ye yazılması denenmedi.
