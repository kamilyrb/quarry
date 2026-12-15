# ADR-0033: Driver soyutlamasının şekli

- **Durum:** Önerildi
- **Tarih:** 2026-12-15
- **Karar verenler:** Kamil (öneri: Faz M adım 1 oturumu)

## Bağlam

ADR-0032 motor başına bir driver ve bir yetenek listesi istiyor, ama şeklini söylemiyor. Faz M'nin ilk adımında
PostgreSQL kodu davranışı değişmeden bu soyutlamanın arkasına alındı; şekli burada kayıt altına alıyoruz, çünkü
MySQL driver'ı buna göre yazılacak. Kısıtlar: mevcut testler aynen geçmeli, yeni bağımlılık eklenmemeli, soyutlama
gerçek ihtiyaçtan büyük olmamalı (ADR-0003'teki uyarı).

## Karar

### 1. Tek trait, enum ile dispatch (`src-tauri/src/driver.rs`)

- **`Driver` trait'i** bir oturumun sözleşmesidir: `connect`, `capabilities`, `info`, `connection`, `execute_with`,
  `cancel`, `close`, `schema_tree`, `columns` ve write unlock metotları (`check_unlock`, `start_unlock`,
  `lock_writes`, `is_current_unlock`, `unlocked_until`, `expire`). Motorun kendi oturum tipi bunu uygular
  (PostgreSQL: `db::Session`).
- **`driver::Session` enum'u** (`Postgres(db::Session)`) her motor için bir varyant taşır ve `Driver`'ı dispatch ederek
  uygular. `Sessions` ve Tauri komutları sadece bu enum'u görür. `dyn Driver` kullanılmadı: trait `async fn`
  içeriyor, `dyn` için `async-trait` bağımlılığı ya da elle kutulama gerekirdi; enum'da `match` eksiksiz olmak zorunda
  olduğundan yeni motor eklenince derleyici doldurulacak her yeri gösterir.
- **Oturum gerektirmeyen parçalar** motor üzerinden `match` eden serbest fonksiyonlardır: `driver::classify(engine,
  sql)`, `driver::mask(engine, sql)`, `driver::capabilities(engine)`. Sorgu geçmişi maskelemeyi ve sınıflandırmayı
  bağlantının motoruyla bunlardan yapar: bir statement'ı onu çalıştıracak motorun parser'ı maskeler.
- PostgreSQL kodu yerinde kaldı (`src-tauri/src/db/`, `classifier.rs`, `redact.rs`); `impl Driver for db::Session`
  sadece mevcut metotlara yönlendirir. Dosyalar taşınmadı; ikinci motor geldiğinde `db/` yeniden adlandırılabilir.

### 2. Yetenek listesi

`Capability`: `read-only-transaction`, `estimate`, `health`, `grid-edit`, `diagram`, `structure`, `paging`,
`full-export`. PostgreSQL hepsini bildirir.

- İsteğe bağlı özellikler trait'te **yoktur**; PostgreSQL'e özel kalırlar. Komutlar onlara
  `Session::postgres(Capability::X)?` ile ulaşır; motor o yeteneği bildirmiyorsa backend reddeder. MySQL aynı özelliği
  kazandığında ilgili metot o zaman ortak bir yere alınır.
- Frontend listeyi `list_engines` komutuyla açılışta bir kez alır (bağlanmadan önce de gerekli: Insights ve Diagram
  panelleri bağlantıları oturum açılmadan listeler) ve `supports(engines, connection, capability)` ile gizler; motor
  adına göre `if` yazılmaz. Liste yüklenmeden hiçbir isteğe bağlı özellik görünmez. Gizleme tek koruma değildir.
- `read-only-transaction` şimdilik sadece bildirilir; ADR-0032'deki "garanti gücü" uyarısı (güçlü / kısmi / yok) MySQL
  ADR'ında bunun üstüne kurulacak.

### 3. Veri formatı

- `Connection.engine` (`postgres`), serde varsayılanıyla: alanı olmayan workspace kayıtları PostgreSQL olarak yüklenir
  ve bir sonraki kayıtta alan yazılır. Bilinmeyen bir motor adı yüklemeyi hata ile durdurur; PostgreSQL sayılmaz.
- Motor `same_target`'ın parçasıdır: motoru farklı bir bağlantı kayıtlı şifreyi devralmaz, korumalı bağlantıda ad
  yazarak onay ister. Ayrıca `WorkspaceStore` kayıtlı bir bağlantının motorunu değiştiren kaydı reddeder (ADR-0032 §3);
  tek motor varken bu yol tetiklenemez, testi MySQL adımında yazılacak.
- `classify_sql` komutu `engine` alır (alan yoksa PostgreSQL, workspace ile aynı kural); frontend API'sinde argüman
  zorunludur, böylece motoru vermeyi unutan çağrı derlenmez. `SessionInfo` değişmedi.
- Workspace okunamazsa (bozuk dosya, bilinmeyen motor) arayüz boş görünmek yerine hatayı bildirir.

### 4. Bilerek yapılmayanlar

- **Motor bağımsız güvenlik mantığı henüz ortak katmana çıkarılmadı.** Unlock durumu, prod yazmasında DB adı onayı ve
  "audit yazılamazsa yazma yok" kontrolü hâlâ `db::Session` içinde. Trait bu metotları zorunlu kılıyor ama
  uygulamayı paylaşmıyor. **MySQL adımının ilk işi** bu mantığı (`execute_with` içindeki mod kararı, `unlocked_write`,
  unlock durumu) ortak bir yere almaktır; MySQL driver'ı bunları yeniden yazmamalı. Şimdi yapılmadı çünkü ikinci
  kullanıcı olmadan neyin ortak olduğu tahmin olurdu ve 43 entegrasyon testinin dayandığı kodu taşımak "davranış
  değişmez" hedefini riske atardı.
- Ortak tipler (`Statement`, `QueryResult`, `Column.table_oid`, `SchemaTree`, `u32` relation kimliği,
  `SessionWarning`) hâlâ PostgreSQL biçiminde; MySQL'in gerçek ihtiyacına göre genelleştirilecek.
- Editör sözdizimi (`@codemirror/lang-sql` PostgreSQL lehçesi) ve `commands.rs`'teki `28…` SQLSTATE kontrolü
  (reddedilen şifreyi önbellekten atma) PostgreSQL'e özel kaldı.
- MongoDB için hiçbir şey tasarlanmadı.

## Değerlendirilen alternatifler

- **`Box<dyn Driver>`:** çalışma zamanında eklenti gibi; ama `async-trait` bağımlılığı ister ve PostgreSQL'e özel
  özellikler için yine downcast gerekir. Motor sayısı derleme zamanında belli. Reddedildi.
- **Trait yok, sadece enum:** daha az kod, ama yeni motorun neyi uygulaması gerektiği tek yerde yazılı olmaz.
  Reddedildi.
- **`Session`'ı şimdi motor bağımsız çekirdek + PostgreSQL backend'i olarak bölmek:** güvenlik mantığını hemen
  paylaşır; ama tek motorla tahmine dayanır ve büyük bir taşıma. MySQL adımına bırakıldı (yukarıda).
- **Yetenekleri `SessionInfo`'da taşımak:** bağlanmadan önce bilinmez; Insights / Diagram panelleri için yetmez.
  Reddedildi.

## Sonuçlar

- Olumlu: kullanıcıya görünen hiçbir şey değişmedi; mevcut testler aynen geçiyor. Yeni motor için yapılacaklar derleyici
  tarafından gösteriliyor (`Engine` ve `driver::Session` üzerindeki `match`'ler, `Driver` impl'i).
- Olumsuz / kabul edilen riskler: trait, güvenlik kurallarını (fail-closed sınıflandırma, modun kayıtlı bağlantıdan
  gelmesi) tiplerle zorlayamıyor; bunlar `Driver` dokümantasyonunda sözleşme olarak yazılı ve her driver
  `db-safety-reviewer`'dan geçiyor. Workspace dosyası daha eski bir sürümle açılırsa `engine` alanı yok sayılır;
  bilinmeyen motor içeren dosya ise bu sürümde hiç yüklenmez.
- Takip edilmesi gerekenler (MySQL adımı; db-safety-reviewer notları dahil):
  - Önce ortak güvenlik çekirdeği. Çekirdek sınıflandırmayı `driver::classify(conn.engine, …)` ile kendisi yapıp
    driver'a sınıflandırılmış statement vermeli (bugün çalıştırma yolu `classifier`'ı doğrudan çağırıyor); modu
    (`opens_read_only`) bir kez çekirdek hesaplamalı; "kapatılan oturumda kuyruktaki hiçbir şey çalışmaz" garantisi de
    çekirdekte olmalı.
  - Read-only garanti gücü isteğe bağlı bir yetenek değil, `Driver`'ın zorunlu bir metodu (güçlü / kısmi / yok) olmalı;
    prod uyarısı buna bağlanır.
  - `Session::postgres` ikinci motorla `require(capability)` + özellik başına dispatch'e bölünmeli; reddetme yolunun
    testi o zaman yazılır. Motor değişikliği reddinin testi de.
  - Bilinmeyen motor tüm workspace yerine sadece o bağlantıyı devre dışı bırakmalı; `estimate` yeteneği olmayan motorda
    yazma onayı "tahmin yok" demeli; şifre reddi kontrolü (`28…`) motor başına olmalı.
