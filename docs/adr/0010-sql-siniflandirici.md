# ADR-0010: SQL sınıflandırıcı (`pg_query` ile, fail-closed)

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

ADR-0004'ün 2. katmanı: her statement çalıştırılmadan önce Rust tarafında sınıflandırılmalı ve read-only modda
`read` dışındaki her şey reddedilmeli. Regex/keyword tabanlı bir kontrol yorumlar, dollar-quote, CTE içine gizlenmiş
`DELETE`, `EXPLAIN ANALYZE` gibi durumlarda kolayca atlatılır. Parser hatası doğrudan güvenlik açığıdır.

## Karar

1. **Parser:** `pg_query` crate'i (PostgreSQL'in kendi parser'ı, `libpg_query`). Sunucunun göreceği ağacın
   aynısını görürüz. Statement bölme de bu parse'dan gelir (`stmt_location` / `stmt_len`), ayrı bir splitter yok.
2. **Sınıflar:** `read` / `write` / `ddl` / `tx-control` / `session` (ADR-0004 ile aynı).
3. **Allowlist, fail closed:** Sadece `SELECT` (VALUES, TABLE dahil), `SHOW`, `EXPLAIN` ve `COPY ... TO STDOUT`
   `read` olabilir. Tanınmayan her statement tipi `ddl` sayılır. Parse edilemeyen girdi reddedilir.
4. **İç içe kontrol:** Parse ağacı JSON'a serialize edilip **tüm** düğümler gezilir (`pg_query`'nin kendi
   iterator'ı bazı düğüm tiplerini atlıyor). `read` bir statement şunlardan biri varsa yükseltilir:
   - herhangi bir yerde `INSERT/UPDATE/DELETE/MERGE` (data-modifying CTE, `COPY (DELETE ... RETURNING)`) → `write`
   - `FOR UPDATE/SHARE` gibi satır kilidi → `write`
   - `SELECT ... INTO` → `ddl`
   - yan etkili yerleşik fonksiyon çağrısı → `write`
5. **Yan etkili fonksiyonlar:** Bilinen yerleşik fonksiyonlar için denylist (`nextval`, `setval`, `set_config`,
   `pg_terminate_backend`, `pg_cancel_backend`, `lo_*`, `dblink*`, `pg_advisory_*`, replication slot
   fonksiyonları, `pg_stat_reset*` ...). Metin argümanını sorgu olarak çalıştıran fonksiyonlar
   (`query_to_xml*`, `table_to_xml*`, `cursor_to_xml*`, `schema_to_xml*`, `database_to_xml*`, `ts_stat`,
   `ts_rewrite`) da bu listede: içlerindeki SQL'i sınıflandırıcı göremez. Adı okunamayan fonksiyon çağrısı
   tehlikeli sayılır.
6. **`EXPLAIN`:** `ANALYZE` yoksa sorgu çalışmaz, `read` sayılır (prod'da UPDATE planına bakabilmek için).
   `ANALYZE` varsa (veya değeri tanınmıyorsa) iç statement'ın sınıfı kullanılır.
7. **Risk bayrakları** (ortamdan bağımsız uyarılar, ADR-0004 §2): `update-without-where`, `delete-without-where`,
   `drop`, `truncate`, `side-effect-function`.
8. **Konumlar:** Her statement için girdideki byte aralığı (`start`, `end`) döner; editör hatalı statement'ı
   işaretleyebilsin diye. Frontend'e geçerken UTF-16 ofsetine çevrilmesi gerekecek.

## Değerlendirilen alternatifler

- **Regex / keyword tarama:** Bağımlılık yok, ama yorum, string, dollar-quote ve CTE'lerle atlatılabilir. Reddedildi.
- **`sqlparser-rs`:** Saf Rust, derlemesi kolay; ama PostgreSQL diyalektini tam desteklemiyor, PG'nin kabul ettiği
  bir statement'ı farklı ağaçla parse edebilir (ya da tersi). Güvenlik katmanında "sunucuyla aynı parser" tercih edildi.
- **Sadece DB katmanına güvenmek (`READ ONLY` transaction):** ADR-0004 tek katmanı yeterli görmüyor.

## Sonuçlar

- Olumlu: Bypass test seti (gizli DML, `EXPLAIN ANALYZE`, çoklu statement, yorum/string içinde `;`, yan etkili
  fonksiyonlar, parse hataları) tek yerde ve gerçek parser'la çalışıyor.
- Olumsuz / kabul edilen riskler:
  - `pg_query` C kodu derliyor (`libpg_query`, bindgen için libclang). Windows/Linux CI'da toolchain kurulmalı.
  - Kullanıcı tanımlı fonksiyonların yan etkisi bilinemez; bunları 3. katman (`READ ONLY` transaction) ve
    4. katman (salt-okuma DB rolü) yakalar. Denylist eksik kalabilir; yeni PG sürümlerinde gözden geçirilmeli.
  - `EXPLAIN` (ANALYZE'sız) yazma statement'ını `read` sayıyor; risk bayrağı yine de taşınıyor.
  - `pg_query` her zaman `standard_conforming_strings = on` gibi parse eder. Sunucuda bu ayar kapalıysa
    `'x\', ...'` gibi bir literal sunucuda farklı biter ve sınıflandırıcının görmediği bir çağrı çalışabilir.
- Takip edilmesi gerekenler (sorgu çalıştırıcı, Faz 1 #2; **zorunlu**):
  - Sınıflandırıcı her çalıştırmadan önce çağrılmalı; statement'lar tek tek, extended protocol ile gönderilmeli.
  - Bağlantıda ve her çalıştırmadan önce sunucunun bildirdiği `standard_conforming_strings` (`ParameterStatus`)
    `on` olmalı; değilse oturum açılırken `on` yapılmalı, olmuyorsa çalıştırma reddedilmeli.
  - Read-only oturumlarda `statement_timeout` ayarlanmalı (`pg_sleep(1e6)` gibi uzun snapshot'lar prod'u yorar).
  - db-safety-reviewer önerisi: yan etkisi bilinemeyen kullanıcı/eklenti fonksiyonları için prod'da
    `pg_proc.provolatile = 'v'` kontrolü (veya bilinen-güvenli fonksiyon allowlist'i) değerlendirilmeli.
  - Etkilenecek obje listesi (onay dialog'u için) henüz üretilmiyor.
