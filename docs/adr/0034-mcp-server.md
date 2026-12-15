# ADR-0034: Claude Code için MCP server (doğal dille sorgulama)

- **Durum:** Kabul edildi
- **Tarih:** 2026-11-10
- **Karar verenler:** Kamil

> **Not (2026-12-15):** Bu karar ve kodu 2026-11-10'da ADR-0031 numarasıyla yazıldı ama commit edilmedi; o numara
> sonra "Proje adı Quarry" için kullanıldı. Karar değişmeden ADR-0034 olarak, güncel `main` üzerine taşındı: adlar
> `quarry-mcp` / Quarry oldu, MCP oturumları driver soyutlamasından (ADR-0033) geçiyor ve keychain'deki izin (`AiGrant`)
> artık bağlantının motorunu da içeriyor. Bugün tek motor PostgreSQL; `search_schema` ve `describe_table`, motorun
> `diagram` ve `structure` yeteneklerini ister.

## Bağlam

Kamil veritabanını doğal dille sorgulamak istiyor ("son 1 ayda SSL kaydı olan company'ler"): ilgili tablolar
bulunsun, SQL yazılsın, sonuç dönsün. Claude Code tabloları bulup SQL yazmayı zaten yapabiliyor; eksik olan,
veritabanına **Quarry'nin güvenlik katmanlarından geçerek** erişmesi. Genel amaçlı PostgreSQL MCP server'ları bu
katmanları atlar ve bağlantı bilgisini (çoğu zaman şifreyle) düz metin bir config'te ister. Bu yüzden ikisi de
kabul edilmez (CLAUDE.md: diskte düz metin şifre yasak).

## Karar

1. **Ayrı bir stdio binary:** `quarry-mcp` (`src-tauri/src/bin/quarry-mcp.rs`, aynı crate, `quarry_lib`'i
   kullanır, MCP için `rmcp`). Claude Code bu binary'yi kendi alt süreci olarak başlatır; Quarry uygulamasının
   açık olması gerekmez ve hiçbir port açılmaz. Kurulum:
   `claude mcp add quarry -- <yol>/quarry-mcp` ya da proje `.mcp.json` dosyası. `.app` paketine `externalBin`
   olarak eklenmesi dağıtım işiyle birlikte yapılır.
2. **Bağlantı başına AI erişimi:** `Connection.ai_access`: `off` (varsayılan) | `schema` | `read`. Korumalı bir
   bağlantıda (prod ya da read-only) seviyeyi yükseltmek, AI erişimi açık bir bağlantıyı prod / read-only yapmak ya da
   AI erişimi açık yeni bir korumalı bağlantı oluşturmak ad yazılarak yapılır (ADR-0012). Değişiklik kaydedilmeden
   önce audit log'a yazılır (`ai-access` olayı; yazılamazsa kaydetme reddedilir). Kamil'in kararı: prod'da `read`
   serbest.
3. **İzin keychain'de, dosyada değil.** Workspace dosyasını kullanıcı olarak çalışan her şey düzenleyebilir, Claude
   Code da (db-safety-reviewer). Dosyaya güvenmek, prod'un seviyesinin ad yazılmadan yükseltilmesine ya da aynı
   id'nin başka bir host'a yöneltilip saklı şifrenin oraya gönderilmesine izin verirdi. Bu yüzden izin keychain'de
   durur ve **mühürlüdür** (2026-12-15, db-safety-reviewer bulguları üzerine):
   - `AiGrant`: seviye, motor, ortam, host, port, kullanıcı, veritabanı, CA dosyası ve grubun bastion'ı.
   - Keychain öğesi `ai-grant:<id>` izin metnini değil, mührünü tutar: `HMAC-SHA256(anahtar, etiket ‖ id ‖ şifre ‖ izin)`.
     Anahtar, uygulamanın ilk izinde ürettiği rastgele değerdir (keychain öğesi `ai-grant-secret`). Sebep: keychain
     erişim listesi **var olan** öğeyi korur, yeni öğe oluşturmak onay istemez; düz metin izin, AI erişimi kapalı bir
     bağlantı için dışarıdan üretilebilirdi. Anahtar okunamadan mühür üretilemez, şifre tahmini de denenemez; şifre
     mesajın içinde olduğu için şifresi değişen ya da silinen bağlantının izni de düşer.
   - Uygulama mührü her kaydetmede ve şifre değişiminde yeniler; önce eski mühür silinir (silinemezse geçersiz bir
     değerle ezilir), en son yenisi yazılır. Seviye `off` ise, saklı şifre yoksa ya da bağlantı silindiyse mühür yoktur.
   - MCP her çağrıda dosyadaki bağlantıdan izni kurar, anahtarı, mührü ve en son şifreyi okur; mühür tutmuyorsa
     reddeder ("Quarry'de açıp kaydedin"). MCP workspace dosyasına ve keychain'e **asla yazmaz**.
   - **Dosyadaki seviye tek başına bir şey ifade etmez.** Uygulama da kaydederken "önceki" seviyeyi mühürden
     doğrular; mührü tutmayan seviye `off` sayılır. Böylece dışarıdan `read` yazılmış bir dosyayı kaydetmek, hangi
     ortamda olursa olsun ad yazdırır ve audit'e `off → read` olarak geçer.
   - Sonuç: grubun bastion'ı ya da bağlantının şifresi değişirse izin düşer; AI erişimi açık bağlantı uygulamada
     (şifresiyle) yeniden kaydedilene kadar MCP onu kullanmaz. Şifresiz kaydedilen bağlantının izni olmaz.
   - `ai-grant` ile başlayan bağlantı id'leri reddedilir (id keychain hesabıdır; öğe şifre diye gönderilmesin).
4. **Araçlar.** Sadece workspace'teki bağlantı id'lerini kabul ederler; host, kullanıcı ya da şifre parametresi
   yoktur, böylece model başka bir sunucuya bağlanamaz.
   - `list_connections`: AI erişimi `off` olmayan bağlantılar (ad, veritabanı, ortam etiketi, erişim seviyesi).
   - `search_schema(connection, text)`: tablo / view / kolon adlarında ve yorumlarında arama (şema ağacı, ADR-0014/0019).
   - `describe_table(connection, schema, table)`: kolonlar, PK / FK, index'ler, yorumlar, tahmini satır sayısı
     (`structure.rs`, ADR-0019).
   - `run_query(connection, sql, limit?)`: sadece `read` seviyesinde. Bağlantının ortamı ne olursa olsun oturum
     **her zaman read-only** açılır (ADR-0011): sınıflandırıcı (fail-closed), statement başına `BEGIN READ ONLY`,
     ayar doğrulaması, volatile kontrolü, portal ile satır limiti, advisory lock kontrolü, read-only timeout'ları.
     Tek statement. Yazma, write unlock, `BEGIN` / `SET` ve kayıtlı sorgu değişikliği MCP'den hiçbir koşulda yok.
5. **Satır limiti** çağrıda verilir (`limit`); verilmezse 100, en fazla `MAX_ROW_LIMIT`. Sonuç kesildiyse cevap
   bunu söyler (`truncated: true`). Değerler grid'deki gibi çözülür (int8 / numeric string, bytea önizleme).
6. **Kimlik bilgileri:** Şifre keychain'den okunur (`secrets.rs`, aynı servis adı). SSH tüneli (ADR-0028), özel CA
   (ADR-0029) ve zorunlu TLS aynen uygulanır. Keychain'de şifre yoksa araç hata verir ("Quarry'de bir kez
   bağlanın"); şifre hiçbir zaman parametre olarak alınmaz. Oturumlar süreç boyunca bağlantı başına önbelleklenir.
7. **İz:** Her `run_query` `history.db`'ye `source = mcp` ile yazılır (ADR-0018 maskeleme kuralları aynen;
   staging / prod maskeli). History panelinde MCP sorguları ayrı işaretlenir. Uygulama ve MCP aynı SQLite
   dosyasına aynı anda yazabilir (busy timeout ve `IMMEDIATE` transaction ile; eski dosyaya `source` kolonu
   yerinde eklenir). Erişim seviyesi ya da izin yüzünden reddedilen çağrılar kaydedilmez.

## Değerlendirilen alternatifler

- **Uygulama içinde, localhost HTTP MCP + token:** Açık oturumları ve önbellekteki şifreleri kullanır, sorguları
  canlı gösterebilir. Ama uygulama açık olmalı ve yerel bir port açılır (token, Origin / DNS rebinding kontrolleri
  gerekir). Stdio daha küçük bir saldırı yüzeyi ve daha az kod demek.
- **Hazır PostgreSQL MCP server'ları:** Read-only katmanlarımız yok, config'te düz metin bağlantı bilgisi var. Red.
- **Uygulama içinde Claude API ile "Ask" paneli:** API anahtarı yönetimi ve ayrı bir UI gerektirir. Aynı araçları
  kullanarak sonra eklenebilir; ayrı bir ADR'ye kalır.

## Sonuçlar

- Olumlu: Claude Code doğal dil sorularını Quarry'nin katmanlarından geçen read-only sorgularla cevaplar; kurulum
  tek komut; yazma yolu hiç yok.
- Olumsuz / kabul edilen riskler:
  - **Sorgu sonuçları modelin bağlamına, yani Anthropic'e gider.** `read` açık bir prod bağlantıda müşteri verisi
    bu yolla çıkar. Kamil bunu kabul etti; seviye bağlantı başına ve varsayılan `off`.
  - **Prompt injection:** Veritabanındaki bir metin modele talimat verebilir. Araçlar read-only olduğu için etkisi
    AI erişimi açık bağlantıları okumakla sınırlı. Ama okunan veri Claude Code'un diğer araçlarıyla (web vb.)
    dışarı gönderilebilir. Claude Code'un izin ayarları bu riski azaltır, sıfırlamaz.
  - Yanlış etiketli STABLE / IMMUTABLE kullanıcı fonksiyonu, read-only okumalarda olduğu gibi yan etki yapabilir
    (ADR-0011'deki risk, azaltılmış ama kapanmamış).
  - İmzasız binary: keychain ilk erişimde (ve her yeniden derlemede) bir kez onay ister. Bu onayı "Always Allow"
    ile vermek, o binary'nin izin ve şifre öğelerini okumasına izin verir; değiştirmesine değil.
  - **`schema` seviyesi tamamen veri dışı değil:** `describe_table` view tanımlarını, varsayılan değerleri, check ve
    kısmi index koşullarını, trigger bilgisini ve yorumları döner; bunlarda literal, token ya da talimat olabilir.
  - **`history.db` ve `audit.log` `ai_access`'e bağlı değil:** Claude Code bu dosyaları kendi araçlarıyla okuyabilir
    (local / dev SQL'i orada açık metin). Bu önceden de vardı; MCP ile Claude Code bu makinede sık bulunan bir ziyaretçi
    olduğu için burada yazılıyor.
  - Audit `ai-access` olayı kaydetmeden önce yazıldığı için, kaydetme sonradan başarısız olursa (ör. keychain) log
    olmamış bir değişikliği gösterebilir (güvenli tarafta hata).
  - **Sunucu dosyaları:** `run_query`, sunucunun kendi dosyalarını okuyan yerleşik fonksiyonları ve view'ları
    reddeder (`pg_read_file`, `pg_ls_dir`, `pg_stat_file`, `pg_hba_file_rules`, `pg_file_settings`, `lo_get`…;
    liste `mcp.rs` içinde). Adla eşleşir: bunları saran kullanıcı fonksiyonu görülmez. Yetkili bir rol katalogdaki
    sırları da okuyabilir (`pg_authid`, `pg_user_mappings`); doğru cevap AI erişimini superuser olmayan bir rolle vermek.
  - **Kalan riskler (2026-12-15):**
    - **Önceden yerleştirilmiş keychain öğeleri (orta, düzeltilmedi, gerçek keychain'de denenmedi).** Uygulama var
      olan öğeyi benimser. Mühür anahtarı ilk izinde üretilir; ondan **önce** `ai-grant-secret` öğesini oluşturan bir
      program anahtarı bilir, şifresi saklı olmayan bir bağlantıya şifre ve mühür de yerleştirip izin üretebilir
      (şifreli sunucuda işe yaramaz, trust / peer kimlik doğrulamada yarar). Aynı şekilde şifresi olmayan bir
      bağlantının öğesini önceden oluşturan program, kullanıcının sonra girdiği şifreyi okuyabilir (MCP'den eski bir
      açık). Önerilen çözüm: `Keychain::set` önce silip sonra yazsın, anahtar uygulama açılışında üretilsin; gerçek
      keychain'de denenmeden yapılmadı.
    - Gerçek macOS keychain davranışı (erişim listesi istemleri, varsayılan keychain'in değiştirilmesi) elle
      denenmedi. Windows / Linux'ta her kullanıcı programı tüm öğeleri okuyabilir; mühür orada bir şey katmaz.
    - İzin CA dosyasının yolunu ve bastion'ın ssh takma adını tutar, içeriklerini değil.
    - Bağlantı diyaloğu seviyeyi dosyadan doldurur; doğrulanmamış seviye diyalogda görünür, kaydetmede ad istenir.
    - MCP süreci silinen / `off` yapılan bağlantının boştaki oturumunu kapatmaz (yeni çağrı yine reddedilir).
- Takip edilmesi gerekenler: History'de MCP filtresi; reddedilen MCP çağrılarının kaydı; `.app` paketine
  binary; isteğe bağlı şirket sözlüğü (şimdilik proje `CLAUDE.md` dosyası yeterli); uygulama içi "Ask" paneli.
