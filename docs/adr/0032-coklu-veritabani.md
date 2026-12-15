# ADR-0032: Çoklu veritabanı desteği ve driver soyutlaması

- **Durum:** Kabul edildi
- **Tarih:** 2026-12-15
- **Karar verenler:** Kamil
- **Yerine geçtiği:** ADR-0003

## Bağlam

ADR-0003 MVP'yi PostgreSQL ile sınırladı ve ikinci bir DB için `Driver` trait'i öngördü; trait yazılmadı.
Bugün backend doğrudan PostgreSQL'e bağlı: `db::Session` `tokio-postgres` kullanıyor, sınıflandırıcı `pg_query`
kullanıyor, metadata / Health / EXPLAIN / grid düzenleme `pg_catalog` sorguları. Quarry artık genel bir veritabanı
aracı olacak: önce MySQL / MariaDB ve MongoDB, sonra Elasticsearch, Cassandra gibi motorlar. Yeni özellikleri
(autocomplete, görsel EXPLAIN) PostgreSQL'e özel yazmaya devam edersek her biri sonra yeniden yazılır; soyutlama
şimdi kurulmalı.

Zor kısım güvenlik. ADR-0004'ün üç katmanından üçüncüsü (veritabanının kendisinin yazmayı reddetmesi) her motorda
aynı güçte değil:

| Motor | Sunucu tarafında read-only | Uygulama tarafında ayrıştırma |
|---|---|---|
| PostgreSQL | `BEGIN READ ONLY` | `pg_query` (PostgreSQL'in kendi parser'ı) |
| MySQL / MariaDB | `START TRANSACTION READ ONLY`; ama DDL örtük commit yapar ve transaction'ın dışına çıkar, `TEMPORARY` tablolara yazılabilir | `sqlparser-rs`, daha gevşek |
| MongoDB | Read-only oturum yok; sadece kullanıcının rolü (`read`) | SQL yok; komut belgeleri |

## Karar

### 1. Kapsam ve sıra

1. **Soyutlama:** mevcut PostgreSQL kodu, davranışı değişmeden driver soyutlamasının arkasına taşınır. Mevcut
   testler değişmeden geçmelidir; bu adımda yeni motor eklenmez.
2. **MySQL / MariaDB:** ilk ikinci motor (SQL ailesi, güvenlik modeli PostgreSQL'e en yakın).
3. **MongoDB:** ilk SQL olmayan motor; konsolu, sonuç görünümü ve sınıflandırıcısı ayrı tasarlanır.
4. **Sonra:** Elasticsearch, Cassandra ve diğerleri.

Her yeni motor kendi ADR'ıyla eklenir: kütüphane seçimi, read-only garantisi, sınıflandırıcı ve bilinen sınırlar.

### 2. Driver soyutlaması

- Backend'de motor başına bir driver: bağlan, oturum bilgisi, çalıştır, iptal, sınıflandır, metadata ağacı.
- Her driver bir **yetenek listesi** bildirir (ör. read-only transaction, EXPLAIN, Health, grid düzenleme, ER
  diyagramı). Frontend olmayan özelliği gizler; motor adına göre `if` yazmaz.
- Soyutlama gerçek ihtiyaçtan büyümez (ADR-0003'teki uyarı geçerli): trait, PostgreSQL ve MySQL'in ortak
  noktalarından çıkarılır; MongoDB geldiğinde gerekirse genişletilir.
- Frontend yine veritabanına doğrudan bağlanmaz.

### 3. Veri formatı

- Bağlantıya `engine` alanı eklenir (`postgres` | `mysql` | `mongodb` …). Alanı olmayan mevcut workspace
  kayıtları `postgres` sayılır; taşıma gerekmez.
- Motor, bağlantı oluşturulduktan sonra değiştirilemez (hedef değişikliği sayılır; yeni bağlantı açılır).

### 4. Güvenlik kuralları (ADR-0004'ün motorlara genişletilmesi)

- **Ortam etiketi ve prod'un varsayılan read-only açılması her motorda aynıdır.** Bir motorun desteklenmesi, prod
  güvenliğinin gevşetilmesi anlamına gelmez.
- **Sınıflandırıcı her motorda fail-closed'dur:** ayrıştırılamayan ya da tanınmayan ifade `write` sayılır ve
  read-only modda reddedilir. MongoDB'de bu bir izin listesidir: sadece bilinen okuma komutları (`find`,
  `$out` / `$merge` içermeyen `aggregate`, `count`, `distinct`, listeleme komutları).
- **MongoDB konsolu JavaScript çalıştırmaz.** Kabuk sözdizimi (`db.coll.find(...)`) ya da komut belgeleri bizim
  ayrıştırıcımızdan geçer; tanınmayan sözdizimi reddedilir.
- **Her driver, read-only garantisinin gücünü bildirir** (sunucu tarafında güçlü / kısmi / yok). Garanti tam
  değilse prod bağlantıda kalıcı bir uyarı gösterilir ve DB tarafında read-only kullanıcı önerilir; bağlantı
  reddedilmez (mevcut karar: tehlikeli yetkili rol reddedilmez, uyarılır). Mümkün olan motorlarda kullanıcının
  yetkileri okunur (MySQL `SHOW GRANTS`, MongoDB `connectionStatus`) ve uyarı buna göre verilir.
- Write unlock, ad yazarak onay, audit log, geçmişte maskeleme ve keychain motor bağımsızdır; her driver bunlardan
  geçer.
- Driver'ı değiştiren ya da yeni driver ekleyen her iş `db-safety-reviewer`'dan geçer.

## Değerlendirilen alternatifler

- **Önce açık PostgreSQL işleri (mTLS, Faz 3), sonra çoklu veritabanı:** her yeni özellik iki kez yazılır; reddedildi.
- **Ortak bir ara katman (ör. `sqlx` `Any` sürücüsü):** sadece SQL motorlarını kapsar; MongoDB ve diğerleri dışarıda
  kalır; ayrıca PostgreSQL'e özel güvenlik ayarlarını (portal, `SHOW` doğrulaması) gizler. Reddedildi.
- **Motor başına ayrı uygulama:** UI, güvenlik dili ve audit tekrarlanır. Reddedildi.

## Sonuçlar

- Olumlu: Quarry genel bir veritabanı aracına dönüşür; yeni özellikler bir kez yazılır, yetenek listesine göre
  açılır.
- Olumsuz / kabul edilen riskler: MySQL ve MongoDB'de prod koruması PostgreSQL kadar güçlü olmayacak; bunu UI açıkça
  söyleyecek. Soyutlama adımı kullanıcıya görünen bir şey eklemez.
- Takip edilmesi gerekenler: MySQL'de DDL'nin örtük commit'i ve `TEMPORARY` tablolar, read-only oturumda gerçek
  sunucuyla test edilmeli (MySQL ADR'ında). MongoDB sonuç görünümü (belge / ağaç / tablo) için tasarım ve mockup.
