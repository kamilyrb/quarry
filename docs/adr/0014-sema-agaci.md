# ADR-0014: Şema ağacı ve katalog sorguları

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

Faz 1'de gezginde bağlantıların altında şema / tablo / view / fonksiyon / sequence / kolon ağacı olmalı. Bu bilgi
`pg_catalog`'dan okunur. Soru: bu sorgular hangi güvenlik katmanlarından geçmeli, ne kadar veri bir seferde yüklenmeli
ve hangi nesneler gösterilmeli?

## Karar

1. **Sabit katalog sorguları, ayrı bir metadata bağlantısında.** `Session::catalog_query` sadece koddaki
   `&'static str` sorguları çalıştırır (sınıflandırıcıdan geçmez), ve bunu kullanıcının oturumunda değil, ilk ihtiyaçta
   açılan **ikinci, her zaman read-only** bir bağlantıda yapar (DataGrip'in yaptığı gibi). Bu bağlantı oturum
   seviyesinde `default_transaction_read_only = on`, `search_path = pg_catalog, pg_temp`, `statement_timeout = 30s`,
   `lock_timeout = 5s` ile açılır; her sorgu ayrıca `READ ONLY` transaction + `SET LOCAL` + `ROLLBACK` içinde çalışır.
   Geri alma başarısız olursa bağlantı bırakılır, sonraki sorgu yenisini açar.
   Sebep (db-safety-reviewer): kullanıcının oturumunda çalışsaydı, read-write'ta zaman aşımı olmayacak, kullanıcının
   açık transaction'ına karışacak ve kuyruktaki statement'ının Stop ile iptalini geciktirecekti. Bedeli: şema ağacı
   açıkken sunucuda bağlantı başına bir oturum daha (`application_name = 'SocViewer (schema)'`).
2. **İki adımda yükleme:** bağlantı açıldığında tek seferde şemalar, ilişkiler (tablo, partitioned tablo, view,
   materialized view, foreign table, sequence) ve fonksiyonlar; kolonlar sadece bir tablo açıldığında (`list_columns`,
   ilişkinin OID'siyle).
3. **Gösterilmeyenler:** `pg_catalog`, `information_schema`, `pg_toast*`, `pg_temp_*`; partition'lar (ebeveyn
   tablo listelenir); bir eklentiye ait nesneler (`pg_depend.deptype = 'e'`, ör. `dblink` fonksiyonları). Kategori başına
   en fazla 500 öğe çizilir, fazlası "N more" olarak belirtilir (ağaç sanallaştırılana kadar; ADR-0019 ile kalktı).
4. **Satır sayısı tahmindir** (`reltuples`) ve öyle gösterilir (`~2.5k`, tooltip "Estimated rows"). Hiç analyze
   edilmemiş tabloda gösterilmez. Kesin sayım için `count(*)` çalıştırılmaz (prod'u yormamak için).
5. **Etkileşim:** Bağlantı adına tıklamak konsolu açar (eskisi gibi); soldaki ok şema ağacını açar. Tabloya tek tık
   kolonları açar; çift tık yeni bir konsolda `SELECT * FROM şema.tablo LIMIT 100;` yazar ama **çalıştırmaz**.
   Tanımlayıcılar sadece gerektiğinde tırnaklanır.
6. Bağlantı düzenlenince önbellekteki şema silinir; "Refresh schema" butonu aktif bağlantının şemasını ve kolon
   önbelleğini yeniler.

7. **Aynı incelemeden çıkan, çalıştırıcıyı (ADR-0011) güçlendiren ek kurallar:**
   - Bizim kontrol sorgularımız kullanıcının `search_path`'indeki sahte bir fonksiyon / operatörü çağıramaz: ayarlar
     `current_setting()` yerine `SHOW` ile okunur; transaction içindeki kontroller `SET LOCAL search_path = pg_catalog,
     pg_temp` ile çalışır ve kullanıcının path'i statement'tan hemen önce geri yüklenir; transaction dışındaki advisory
     lock kontrolü tamamen `pg_catalog.` ve `OPERATOR(pg_catalog.=)` ile nitelenir. Test: varsayılan `search_path`'inde
     tuzak fonksiyon ve operatör olan bir rol.
   - **İptal sayacı (cancel epoch):** her Stop sayacı artırır; kilit için beklerken ya da hazırlık aşamasındayken Stop
     basılan statement hiç başlamaz (`cancelled`).

## Değerlendirilen alternatifler

- **`information_schema` görünümleri:** Standart ama yavaş ve PostgreSQL'e özgü nesneleri (materialized view,
  partition) iyi göstermiyor. `pg_catalog` tercih edildi.
- **Her seviyeyi ayrı ayrı lazy yüklemek:** İlk açılış daha hafif ama her tıklamada bir round trip. Çoğu veritabanında
  tek sorgu yeterince küçük; çok büyük şemalar için sanallaştırma ve arama sonra eklenecek.
- **Katalog sorgularını kullanıcının oturumunda çalıştırmak:** Bağlantı sayısı artmaz; ama yukarıdaki üç sorun
  (zaman aşımı, transaction karışması, gecikmiş Stop). Reddedildi.
- **Katalog sorgularını sınıflandırıcıdan geçirmek:** Gereksiz (sabit SQL) ve `obj_description` gibi fonksiyonlar
  yüzünden volatile kontrolüne takılabilirdi. Bunun yerine sabit sorgu + READ ONLY transaction.

## Sonuçlar

- Olumlu: Ağaç tek round trip ile açılıyor; read-only oturumların güvenlik katmanı katalog sorgularında da geçerli.
- Olumsuz / kabul edilen riskler: Binlerce tablolu şemalarda ilk yükleme büyük olabilir; ağaç henüz sanallaştırılmadı,
  ağaçta nesne araması yok. Metadata bağlantısı kullanıcının transaction'ını görmez: kullanıcı aynı transaction'da
  yeni bir tablo oluşturduysa, commit edene kadar ağaçta görünmez.
- Takip edilmesi gerekenler: ağaç sanallaştırma ve nesne araması, tablo yapısı / DDL görünümü (Faz 2), index /
  constraint / trigger düğümleri.
