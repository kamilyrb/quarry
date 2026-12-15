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
   id'nin başka bir host'a yöneltilip saklı şifrenin oraya gönderilmesine izin verirdi. Bu yüzden uygulama her
   kaydetmede keychain'e `ai-grant:<id>` öğesini yazar: seviye, ortam, host, port, kullanıcı, veritabanı, CA dosyası
   ve grubun bastion'ı (`AiGrant`); seviye `off` olunca ve bağlantı silinince öğe silinir. MCP her çağrıda dosyadaki
   bağlantıdan aynı yapıyı kurar ve keychain'deki ile **birebir aynı değilse reddeder** ("Quarry'de açıp
   kaydedin"). Keychain öğesi uygulamanın erişim listesiyle korunur; başka bir programın onu değiştirmesi ya da
   silmesi macOS onayı gerektirir. MCP workspace dosyasına ve keychain'e **asla yazmaz**. Grubun bastion'ı
   değişirse izin geçersiz olur; bağlantı uygulamada yeniden kaydedilene kadar MCP onu kullanmaz.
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
  - **Açık bulgular (db-safety-reviewer, 2026-12-15; karar bekliyor):**
    - *İzin sahte üretilebilir olabilir (doğrulanmadı).* macOS keychain erişim listesi var olan öğeyi korur; yeni
      öğe oluşturmak onay istemez. AI erişimi `off` olan bağlantının `ai-grant:<id>` öğesi yoktur, dolayısıyla
      kullanıcı olarak çalışan bir program öğeyi kendisi oluşturup workspace dosyasını ona uydurabilir; 3. maddedeki
      "macOS onayı gerektirir" cümlesi bu durumu kapsamıyor. Önerilen çözüm: izni şifreyle imzalamak
      (`HMAC(şifre, izin)`) ya da şifreyle aynı keychain öğesinde tutmak. Gerçek keychain'de elle denenmeli.
    - *Dışarıdan değiştirilmiş dosya, uygulamada "Kaydet" ile aklanır.* Onay ve audit "önceki" seviyeyi dosyadan
      okuyor; dosyada `read` yazılmışsa kaydetme ad yazdırmaz ve audit yazmaz. Çözüm: kaydetmede önceki seviyeyi
      keychain'deki izinle karşılaştırmak, uyuşmuyorsa `off` saymak.
    - *Yetkili rolle sunucu dosyaları okunabilir* (`pg_read_file`, `pg_ls_dir` okuma sayılır) ve sonuç modele gider.
      Çözüm: MCP oturumunda bu fonksiyonları reddetmek ya da superuser rolde `read` seviyesini reddetmek.
    - Küçükler: MCP süreci silinen / `off` yapılan bağlantının boştaki oturumunu kapatmıyor; bağlantı id'sinde `:`
      reddedilmiyor; izin CA dosyasının yolunu tutar, içeriğini değil.
- Takip edilmesi gerekenler: History'de MCP filtresi; reddedilen MCP çağrılarının kaydı; `.app` paketine
  binary; isteğe bağlı şirket sözlüğü (şimdilik proje `CLAUDE.md` dosyası yeterli); uygulama içi "Ask" paneli.
