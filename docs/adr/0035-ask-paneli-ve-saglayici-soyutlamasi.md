# ADR-0035: Uygulama içi Ask paneli ve model sağlayıcı soyutlaması

- **Durum:** Kabul edildi; varsayılan sağlayıcı ve reddedilen "Claude Code'u arka planda çalıştırmak" alternatifi
  ADR-0036 ile değişti (Claude API seçenek olarak kaldı)
- **Tarih:** 2026-12-15
- **Karar verenler:** Kamil

## Bağlam

ADR-0034 doğal dille sorgulamayı Claude Code + MCP ile getirdi; soru Claude Code'da sorulur. Kamil aynı işi
uygulamanın içinde, editörün yanında bir panelden yapmak istiyor (SQL üret, açıkla, hatayı düzelt) ve modelin
Claude'a bağlı kalmamasını, ileride başka sağlayıcıların da seçilebilmesini istiyor.

Quarry'nin içinde model yoktur: her soru, şema bilgisi ve (`read` seviyesinde) sonuç satırları seçilen sağlayıcıya,
yani makinenin dışına gider. Bu yüzden "hangi sağlayıcı" bir güvenlik ayarıdır, görsel bir tercih değil.

## Karar

1. **Panel.** Console'un yanında bir "Ask" paneli. İlk sürüm üç iş yapar: SQL üret, SQL açıkla, hatayı düzelt.
   Üretilen SQL **editöre konur, otomatik çalıştırılmaz**; çalıştırmak kullanıcının eylemidir ve mevcut
   korumalardan geçer (ADR-0004, ADR-0011). Kendi kendine sorgu çalıştıran "Agent" modu ilk sürümde yoktur; o iş
   için Claude Code + MCP durur.
2. **Araçlar ve güvenlik sağlayıcıdan bağımsızdır.** Panel, MCP sunucusunun araçlarını ve kurallarını aynen kullanır
   (`mcp.rs`: `search_schema`, `describe_table`, `run_query`; bağlantı başına `ai_access`, her zaman read-only
   oturum, sunucu dosyası fonksiyonlarının reddi, History'de kaynak işareti). Modelin çağırabildiği başka araç
   yoktur; araç döngüsünü Quarry'nin Rust tarafı yürütür, frontend sağlayıcıya doğrudan bağlanmaz.
3. **Sağlayıcı soyutlaması.** Driver soyutlamasındaki gibi küçük bir arayüz: soru + araç listesi girer, akan cevap
   ve araç çağrıları çıkar. İlk uygulama Claude (Anthropic API). İkinci uygulama, ihtiyaç çıkınca, OpenAI uyumlu
   uç nokta (tek uygulamayla OpenAI, yerel Ollama ve şirket içi ağ geçitleri). İkincisi yazılmadan arayüz
   genişletilmez.
4. **Seçim ve anahtar.** Sağlayıcı, model ve (varsa) uç nokta ayarlardan seçilir. API anahtarı yalnızca OS
   keychain'de durur (diskte düz metin yasak).
5. **Sağlayıcı değişimi görünür ve kayıtlıdır.** AI erişimi açık bir bağlantı varken sağlayıcıyı ya da uç noktayı
   değiştirmek audit log'a yazılır ve panel, verinin gittiği sağlayıcıyı her zaman gösterir. Korumalı bir
   bağlantıda yeni sağlayıcıyla ilk kullanım açık onay ister: prod için verilen `read` izni, sonradan seçilen
   başka bir servise sessizce geçmez.

## Değerlendirilen alternatifler

- **Claude Code'u arka planda çalıştırmak (`claude -p` + Quarry MCP):** en az kod, anahtar saklamak gerekmez,
  mevcut abonelik kullanılır. Reddedildi: yalnızca Claude'a özgü, seçilebilir sağlayıcı hedefiyle çelişir ve
  makinede Claude Code kurulu olmasını ister. Claude Code + MCP ayrı bir kullanım olarak kalır.
- **VS Code eklentisi:** Quarry'nin oturumlarını, ortam etiketlerini ve korumalarını eklentide yeniden kurmak
  gerekir; ürünün dışında ikinci bir yüzey. Reddedildi.
- **Yalnızca yerel model:** hiçbir şey dışarı çıkmaz, ama SQL kalitesi belirgin düşer. İlk sürüm değil;
  3. maddedeki OpenAI uyumlu uç nokta ile sonradan gelir.
- **Bütün sağlayıcıları baştan yazmak:** kullanılmayan kod. Reddedildi.

## Sonuçlar

- Olumlu: soru sormak için uygulamadan çıkmak gerekmez; güvenlik kuralları tek yerde (MCP araçları) kalır;
  sağlayıcı eklemek tek bir arayüzü uygulamaktır.
- Olumsuz / kabul edilen riskler:
  - Soru, şema ve `read` seviyesinde satırlar dış bir servise gider. Prod verisi çıkmasın isteniyorsa bağlantı
    `schema` seviyesinde tutulur (model şemadan SQL yazar, sonuç makinede kalır).
  - Quarry ilk kez kendi başına ağ isteği atan ve API anahtarı saklayan bir uygulama olur.
  - ADR-0034'teki açık keychain riski (önceden yerleştirilmiş öğeler) API anahtarı için de geçerlidir.
  - Veritabanından gelen metin (yorumlar, view tanımları, satırlar) modele talimat gibi görünebilir; modelin
    yazma aracı olmadığı ve SQL otomatik çalışmadığı için etkisi, kullanıcıya yanlış SQL önermekle sınırlıdır.
- Takip edilmesi gerekenler: panel ve Claude sağlayıcısının yazılması (`db-safety-reviewer` incelemesiyle);
  OpenAI uyumlu sağlayıcı; Optimize SQL / Convert Dialect / Sample Data istemleri; Agent modu ayrı bir karar.

## Uygulama notu (2026-12-15)

İlk sürüm yazıldı (`src-tauri/src/ask.rs`, `src/features/ask/`). Karardan sapma yok; kararın açık bıraktığı
ayrıntılar şöyle çözüldü:

- **Hedef mühürü.** Anahtar keychain'de, "sağlayıcı + uç nokta" hedefiyle birlikte uygulama anahtarıyla
  mühürlenir (model adı da mühre girer: model adına göre yönlendiren bir gateway'de dosya düzenlenerek
  başka servise geçilemesin). Ayar dosyası (`ask.json`) elle değiştirilirse mühür tutmaz ve hiçbir şey gönderilmez; hedef
  değiştirildiğinde eski anahtar yeni hedefe taşınmaz, yeniden girilir. Bu yüzden ayarlar ve anahtar tek komutla
  kaydedilir.
- **Korumalı bağlantı onayı** bağlantı adı yazılarak verilir; onay keychain'de bağlantı kimliği + hedef + AI izni
  üzerine mühürdür. Uç nokta ya da erişim seviyesi değişince yeniden sorulur. Model değişimi yeniden onay
  istemez (aynı servis); model her zaman panelde görünür.
- **Modele verilen araçlar** bağlantı parametresi almaz (panel tek bağlantıya bağlıdır), `list_connections`
  verilmez, `run_query` yalnızca `read` seviyesinde sunulur ve satır limiti 100'dür. Bir soru en çok 12 model turu
  sürer.
- **Fix error** hata mesajını ve statement'ı gönderir; bunlar `schema` seviyesinde de gider (kullanıcının kendi
  yazdığı metin ve sunucunun hata metni; satır içerebilir, ör. unique ihlali).
- **Claude API:** varsayılan model `claude-opus-5-5`, API sürümü `2026-10-21`, yönlendirme (redirect) kapalı. Sunucu
  tarafı model yedeği (fallback) açılmadı: panelde yazan modelden başkası cevap vermesin.
- Cevaplar sekme başına yalnızca bellekte tutulur; sorular History'ye yazılmaz, modelin çalıştırdığı sorgular
  "Ask" kaynağıyla yazılır.

**db-safety-reviewer incelemesi (2026-12-15).** Yazma ya da erişim genişletme yolu bulunmadı. Düzeltilenler:
istekler `HTTP_PROXY` üzerinden gitmez (yerel gateway'de anahtar açık giderdi); model mühre eklendi; `pg_authid`,
`pg_shadow`, `pg_user_mapping(s)`, `pg_subscription` AI araçlarına kapatıldı (MCP için de); Stop, çalışan sorguyu
iptal eder ve sonucunu bekler (History kaydı düşmez); cevap başına en çok 30 araç çağrısı; "Insert into editor"
metni seçmez ve odağı editöre taşımaz (bir sonraki ⌘↵ modelin SQL'ini çalıştırmasın); Explain, statement
bulunamazsa editörün tamamını göndermez; akış okuyucusunda boyut sınırları; `schema` metni hata mesajının değer
içerebileceğini söyler.

Açık kalanlar (kabul edildi, takip):
- Panelin read-only oturumları, AI erişimi kapatılsa ya da bağlantı silinse de uygulama kapanana kadar açık kalır
  (veri akmaz: her çağrıda izin yeniden kontrol edilir).
- Stop, aynı bağlantıda başka bir sekmenin Ask sorgusunu da iptal eder (oturum bağlantı başına ortaktır).
- AI oturumlarında `statement_timeout` konsolla aynıdır (5 dk); `pg_sleep` gibi ağır okumalar mümkündür.
- `read_only` bayrağı AI izninin mührüne dahil değildir: prod olmayan read-only bir bağlantıda dosya düzenlenerek
  sağlayıcı onayı atlanabilir (prod'da atlanamaz, ortam mühürlüdür).
- Gerçek keychain, gerçek Claude API ve https uç noktanın proxy arkasındaki davranışı denenmedi.

## Not (2026-12-21): Read seviyesinde cevap sonuçtur

Native denemede panel "kaç tablo var?" sorusuna sayı yerine SQL verdi. Sistem prompt'u değişti: bağlantının AI
erişimi `read` ise model veriyle ilgili soruyu salt okunur sorguyu kendi çalıştırarak cevaplar ve çalıştırdığı
ifadeyi gösterir; `schema` ise eskisi gibi yalnızca SQL verir. Güvenlik davranışı değişmedi: sorgu aracı `read`
seviyesinde zaten vardı (ADR-0034), cevaptaki SQL'i uygulama yine çalıştırmaz. Düğme "Generate SQL" yerine "Ask".
