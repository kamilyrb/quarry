# ADR-0011: PostgreSQL oturumu, sorgu çalıştırıcı ve keychain

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

ADR-0004'ün 3. katmanı (PostgreSQL `READ ONLY` transaction) ve ADR-0010'un zorunlu takipleri bir sorgu
çalıştırıcı gerektiriyor. Şifrelerin nerede durduğu, oturum modunun kim tarafından seçildiği ve sonuçların
frontend'e hangi biçimde gittiği de bu adımda belirleniyor.

İlk taslak db-safety-reviewer'dan iki tur geçti. Bulunan önemli açıklar şunlardı:
- Kullanıcı tanımlı bir fonksiyon `pg_terminate_backend`/`dblink_exec` çağırarak read-only oturumdan dışarı etki
  edebiliyordu; `READ ONLY` transaction bunları durdurmuyor.
- Frontend `upsert_connection` ile prod'u `dev` yapıp read-write oturum açabiliyordu.
- İptal yarışı oturumu aborted transaction'da bırakabiliyordu; satır limiti sunucunun işini azaltmıyordu; TLS yoktu.
İkinci tur, ad bazlı volatile kontrolünün atlatılabildiğini gösterdi: attribute notation (`t.f`), cast, domain
CHECK, aggregate, `BETWEEN`/`IN (subquery)`/`CASE`, kendini `STABLE` diye etiketleyen fonksiyon. Ayrıca kuyrukta
bekleyen bir statement disconnect'ten sonra çalışabiliyordu. Aşağıdaki kararlar bunları (kapatılabildiği kadarıyla) kapatıyor.

## Karar

1. **Sürücü: `tokio-postgres`** (`sqlx` değil). Tek bağlantı = tek oturum; `CancelToken` ile iptal; portal ile
   sınırlı satır okuma. `sqlx`'in pool / compile-time query özellikleri bir DB istemcisinde işe yaramıyor.
2. **Mod frontend'den gelmez.** `connect(connectionId)` bağlantıyı diskteki workspace'ten okur, modu
   `Connection::opens_read_only()` belirler (prod her zaman, diğerleri opt-in). Mod oturum boyunca sabittir.
3. **Korumalı değişiklikler ayrı ve onaylı bir komut.** `upsert_connection` şunları reddeder (`confirmation_required`):
   prod'dan çıkmak, read-only'yi kapatmak, ve prod ya da read-only bir bağlantının adını, host / port / kullanıcı /
   veritabanını değiştirmek (keychain şifresi bağlantı id'sine bağlı; sessizce başka hosta gitmesin, iki adımlı
   "önce yeniden adlandır" hilesi olmasın). Bunların tek yolu `confirm_connection_change(connection, confirmation)`;
   `confirmation` bağlantının mevcut adı olmalı (ADR-0004'teki "adını yazarak onayla" deseni). Güvenliği artırmak onay
   istemez. Backend, onayı bir insanın yazdığını kanıtlayamaz; bu UI'ın sorumluluğu.
   Bir bağlantı kaydedildiğinde açık oturumu kapatılır: kuyrukta bekleyen statement'lar da çalışmaz (`closed`
   bayrağı), ve kayıt sırasında devam eden bir `connect` oturumunu kuramaz (bağlantı başına generation sayacı).
4. **Read-only çalıştırma sırası** (her statement için):
   1. `classifier::check_read_only` (2. katman). Tam olarak **bir** statement olmalı; boş ya da çoklu girdi reddedilir.
   2. `BEGIN READ ONLY` + `SET LOCAL standard_conforming_strings = on`, `statement_timeout = 300s`, `lock_timeout = 5s`.
   3. `current_setting(...)` ile bu ayarlar ve `transaction_read_only = on` doğrulanır; değilse çalıştırılmaz (`unsafe_session`).
   4. **Volatile kullanıcı kodu kontrolü (best effort):** sınıflandırıcı statement'taki fonksiyon adlarını,
      kolon / attribute adlarını (`t.f` bir fonksiyon çağrısı olabilir), operatörleri (`BETWEEN`, `IN (subquery)`,
      `CASE x WHEN`, `JOIN USING`/`NATURAL` için örtük karşılaştırma operatörleri dahil) ve cast edilen tip
      adlarını toplar. Executor bunları `pg_proc` / `pg_operator` / `pg_cast` / `pg_type` ile eşleştirir ve
      kullanıcı tanımlı (OID ≥ 16384, şemadan bağımsız; `pg_catalog`'a kurulan eklentiler dahil) `VOLATILE` bir
      fonksiyon, destek fonksiyonu volatile olan bir aggregate, volatile fonksiyonlu bir cast ya da constraint'li
      bir domain bulursa reddeder (`volatile_function`). Ad bazlı eşleşme tüm şema ve overload'ları kapsar,
      yani fazla reddedebilir. **Ama eksiksiz değildir:** kendini `STABLE`/`IMMUTABLE` diye yalan etiketleyen
      fonksiyonlar, varsayılan argüman ifadeleri, view içindeki çağrılar ve yerleşik tiplerin örtük cast'leri
      görülmez. Bunlara karşı tek gerçek koruma salt-okuma yetkili DB rolü (4. katman). Yerleşik volatile
      fonksiyonlar için ADR-0010 denylist'i geçerli.
   5. Statement extended protocol ile tek başına gönderilir ve **portal** üzerinden en fazla `1001` satır istenir;
      sunucu kalanını üretmez.
   6. Her durumda `ROLLBACK`. Hata sonrası `ROLLBACK` da başarısız olursa transaction durumu bilinmiyor demektir:
      oturum kapatılır (`not_connected`), içinde başka statement çalıştırılmaz.
   7. `ROLLBACK`'ten sağ çıkan advisory lock varsa serbest bırakılır ve statement hata ile döner.
   Bağlantı açılırken oturum seviyesinde de `default_transaction_read_only = on`, `standard_conforming_strings = on`,
   `statement_timeout`, `lock_timeout` ve `idle_in_transaction_session_timeout = 60s` ayarlanır. Startup `options`
   parametresi PgBouncer'da reddedildiği için kullanılmadı; `SET LOCAL` transaction pooling'de de çalışır.
5. **İptal** yalnızca kullanıcının statement'ı çalışırken gönderilir (prelude/doğrulama sırasında değil).
   `disconnect` oturumu kapatır: çalışan statement iptal edilir, bekleyenler ve henüz hazırlık aşamasında olanlar
   çalışmaz.
6. **Yetki uyarıları (4. katman görünür hale geliyor):** Read-only oturum açılırken rolün `superuser` olup olmadığı,
   `pg_signal_backend` / `pg_write_all_data` üyeliği ve `dblink` / `postgres_fdw` kurulu olup olmadığı kontrol
   edilir ve `SessionInfo.warnings` ile döner. UI bunları bağlıyken sürekli göstermeli. Şimdilik **reddedilmiyor**.
7. **Read-write oturumda** da her statement'tan önce `standard_conforming_strings = on` zorlanır ve doğrulanır
   (risk bayrakları da sınıflandırıcıya dayanıyor). İstisna: `tx-control` statement'ları; ifade içermezler ve
   aborted bir transaction'da `ROLLBACK` çalışabilmeli. RW'de sarmalayan transaction yok (VACUUM, kullanıcının
   kendi `BEGIN`'i çalışsın diye); satır limiti burada sunucu işini azaltmaz.
8. **TLS:** loopback dışındaki her host için TLS **zorunlu** ve sertifika + host adı doğrulanır (`native-tls`,
   OS sertifika deposu). Loopback'te TLS yok. Özel CA / self-signed sertifika ve SSH tüneli Faz 2'de.
9. **Şifreler OS keychain'de** (`keyring` v4, varsayılan `v1` özelliği: macOS Keychain, Windows Credential Manager,
   Linux Secret Service/zbus). Servis adı `dev.socviewer.connection`, hesap = bağlantı id'si. Workspace JSON'ında
   şifre yok. `set_password` sadece var olan bağlantılar için çalışır.
   **Güncelleme (2026-10-24):** Keychain'den okunan şifreler uygulama açık kaldığı sürece **bellekte** önbelleğe alınır
   (`CachedSecrets`); diske yazılmaz, şifre değişince/silinince güncellenir, reddedilen okuma önbelleğe alınmaz. Sebep:
   macOS "Her Zaman İzin Ver"i kod imzasına bağlar; her bağlantı açılışında yeniden okumak, imza değiştikçe (her dev
   derlemesi) tekrar tekrar izin sordurur. Artık her uygulama açılışında en fazla bir kez sorar. Dev derlemelerinde
   her yeniden derlemede bir kez sorması imzadan kaynaklanır; imzalı release sürümünde olmaz.
   Kurallar (db-safety-reviewer): okuma sırasında araya giren bir `set`/`delete` (ör. izin penceresi açıkken bağlantı
   yeni hosta taşındı) eski değeri önbelleğe geri yazamaz (bağlantı başına sürüm sayacı); sunucu şifreyi reddedince
   (SQLSTATE 28xxx) önbellek o bağlantı için boşaltılır. Şifreler uygulama boyunca bellekte düz metin durur ve silinince
   sıfırlanmaz; masaüstü uygulamanın tehdit modelinde kabul edildi. İleride bağlantı silme komutu `secrets.delete`
   çağırmalı.
10. **Sonuç formatı:** Her hücre JSON değeri. JS'te kesinliği kaybolacak tipler (`int8`, `numeric`, `money`) string.
    Çözücüsü olmayan tipler `<typename>` olarak gösterilir. En fazla 1000 satır (`truncated: true`); sayfalama
    sonuç grid'i ile gelecek.
11. **Hatalar yapılandırılmış:** `{ code, message, sqlstate?, position?, kind?, start?, end? }`.

## Değerlendirilen alternatifler

- **`sqlx`:** Pool ve makrolar gereksiz; iptal ve oturum kontrolü daha dolaylı.
- **Simple query protocol (metin sonuç):** Tip çözmek kolaylaşırdı ama tek mesajda birden fazla statement
  gönderilebilir. ADR-0004 extended protocol istiyor. Reddedildi.
- **Volatile fonksiyonlar için allowlist:** En sıkısı bu, ama `pg_catalog` dışındaki her fonksiyonu tek tek
  onaylamak gerekir. Önce ad bazlı volatility kontrolü; gerekirse allowlist eklenebilir.
- **Tehlikeli yetkili rollerle read-only bağlantıyı reddetmek:** Daha güvenli, ama birçok ekip prod'a hâlâ geniş
  yetkili rolle bağlanıyor. Şimdilik uyarı; ileride prod için opsiyonel "zorunlu" ayar olabilir.
- **TLS'i Faz 2'ye bırakmak (`NoTls`):** Prod şifresi ve verisi düz metin giderdi. Reddedildi.
- **Modu frontend'in göndermesi / env değişikliğine serbestçe izin vermek:** UI hatası = güvenlik açığı. Reddedildi.

## Sonuçlar

- Olumlu: 3. katman sınıflandırıcıdan bağımsız test ediliyor: sınıflandırıcı atlansa bile `CREATE TABLE` 25006 ile
  reddediliyor, `set_config` değişiklikleri kalıcı olmuyor, advisory lock kalmıyor. Volatile kullanıcı
  fonksiyonu / operatörü ile `pg_terminate_backend` çağırma denemesi reddediliyor.
- Olumsuz / kabul edilen riskler:
  - **Volatile kontrolü eksiksiz değil** (yukarıda 4.4). Yalan volatility etiketi, varsayılan argümanlar ve view
    içindeki fonksiyonlar geçer. Bunu sadece salt-okuma DB rolü kapatır; yetki uyarıları bu yüzden var.
    **Kamil'in kararı (2026-10-24):** tehlikeli yetkili rolle prod'a bağlanmak reddedilmez, uyarı gösterilir; ve
    read-only'de sadece volatile kullanıcı kodu engellenir (tüm kullanıcı fonksiyonlarını engellemek yerine).
  - Ad bazlı kontrol bazı meşru okumaları reddeder: `public` şemasındaki `uuid_generate_v4()`, adı bir volatile
    kullanıcı fonksiyonuyla aynı olan bir kolon, constraint'li domain'e cast.
  - Self-signed sertifikalı sunuculara şimdilik bağlanılamaz.
  - Read-write oturumda transaction-pooling proxy arkasında `SET` ile statement farklı backend'e gidebilir.
  - Çok boyutlu diziler düz liste olarak dönüyor.
- Takip edilmesi gerekenler: write unlock akışı (süreli mod değişimi + audit), sayfalama, özel CA/SSH, frontend'de
  byte → UTF-16 ofset çevirisi, bağlantı dialog'unda `confirmation_required` onay akışı, yetki uyarılarının UI'da gösterimi.
