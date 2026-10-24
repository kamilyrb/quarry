# ADR-0018: Yerel sorgu geçmişi ve audit görüntüleyici

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

Gezgin çubuğundaki "History" boştu. Kullanıcı daha önce çalıştırdığı sorguyu bulup yeniden açabilmeli; ayrıca
ADR-0016'nın audit log'u (`audit.log`) uygulama içinden görülebilmeli. Sorgu geçmişi diske yazılır ve prod sorguları
müşteri verisi içerebilir (`WHERE email = '...'`); bu yüzden nerede ve hangi biçimde saklanacağı bir güvenlik kararı.

## Karar

1. **Depolama: SQLite** (`rusqlite`, `bundled`), uygulama veri klasöründe `history.db`. Dosya `0600` izinle açılır
   (SQLite journal dosyasına aynı izni verir), `secure_delete` açık. Faz 2'deki kayıtlı / parametreli sorgular da
   aynı veritabanına girecek. Dosya ilk kullanımda açılır; açılamazsa uygulama yine çalışır.
2. **Ne kaydedilir:** `execute_query`'ye gelen her statement, backend'de, çalıştıktan sonra: zaman, bağlantı id'si,
   **o anki** bağlantı adı / ortam / veritabanı, statement türü, sonuç (`ok` / `error` / `blocked` / `cancelled`),
   etkilenen satır, süre, SQLSTATE. `not_connected` ve boş sorgu kaydedilmez (hiçbir şey çalışmadı). Aynı bağlantıda
   art arda aynı statement tek kayda katlanır (`runs` sayacı; ör. "daha fazla getir").
3. **Maskeleme** (`src-tauri/src/redact.rs`): `staging` ve `prod` bağlantılarda, ayrıca her ortamda
   sınıflandırıcının `sensitive` dediği statement'larda metin **maskeli** saklanır. Statement önce `pg_query` ile
   parse edilmeli (edilemiyorsa metin **hiç saklanmaz**, `sql = NULL`); sonra **orijinal metnin scanner token'ları**
   üzerinden yorumlar silinir ve her string / sayı literal'i (`Sconst`, `Usconst`, `Bconst`, `Xconst`, `Iconst`,
   `Fconst`) `$1, $2…` ile değiştirilir; tanınmayan token'da metin saklanmaz. Deparse + `pg_query::normalize` ilk
   denendi ve db-safety-reviewer iki açık buldu: deparse `ALTER ROLE r SET k = 'gizli'` değerini identifier'a
   çeviriyor, normalize ise DDL/utility statement'lardaki sayıları (`CREATE TABLE … AS … WHERE pan = 4111…`)
   bırakıyor. Token yöntemi ikisini de kapatır; audit log'daki `sensitive` maskeleme de aynı fonksiyona geçti.
   `sensitive` listesi genişletildi: `ALTER ROLE/DATABASE … SET`, `ALTER SYSTEM`, `SET`, ve şifre/anahtar/bağlantı
   cümlesi alan fonksiyonlar (`set_config`, `crypt`, `pgp_*`, `dblink*` …).
   Maskeli kayıtlarda sunucu hata mesajı da saklanmaz (mesajlar veri alıntılayabilir), sadece SQLSTATE.
   `local` ve `dev` tam metin saklar. Bir bağlantı sonradan staging/prod yapılırsa, kaydedilirken o bağlantının
   açık metin kayıtları da maskelenir.
4. **Geçmiş bir güvenlik katmanı değildir:** kayıt hatası sorguyu engellemez (stderr'e yazılır). Audit log ise
   ADR-0016'daki gibi fail closed kalır; ikisi ayrı dosyalar.
5. **Saklama:** en yeni 10.000 kayıt; eskileri her eklemede silinir. "Clear" iki adımlı onayla hepsini siler ve
   `VACUUM` ile dosyayı sıkıştırır.
6. **Arayüz:** History panelinde iki görünüm. *Queries*: arama (metin + bağlantı adı), "bu bağlantı" filtresi,
   sayfalama; kayda tıklamak o bağlantıda **yeni bir konsol sekmesi** açar ve metni editöre koyar (çalıştırmaz;
   tüm onay ve read-only kuralları normal çalıştırmadaki gibi geçerli). Maskeli kayıt açılınca `$n`'lerin
   doldurulması gerektiği söylenir; silinmiş bağlantının kaydı açılmaz. *Audit*: `audit.log`'un son 500 olayı,
   en yeni üstte, salt okunur; bozuk satır gizlenmez, "okunamadı" olarak gösterilir.

## Değerlendirilen alternatifler

- **JSONL (audit gibi):** Bağımlılık yok; ama arama, sayfalama ve budama tüm dosyayı okumayı gerektirir, kayıtlı
  sorgular için yine SQLite gerekirdi.
- **Prod'da tam metin:** En kullanışlı; ama müşteri verisi yerel diske düşer, makine yedeklerine ve kopyalarına gider.
- **Prod hiç kaydedilmesin:** En güvenli; ama prod'da en çok ihtiyaç duyulan "dün çalıştırdığım sorgu" kaybolur.
  Maskeli biçim sorgu şeklini korur, değerleri tutmaz.
- **Ön yüzde kaydetmek:** Engellenen (frontend'in hiç göndermediği) statement'lar da girerdi; ama backend'i atlayan
  bir yol açardı ve maskeleme `pg_query` gerektirir. Kayıt backend'de.

## Sonuçlar

- Olumlu: Geçmiş aranabilir ve tekrar açılabilir; prod sorgularının şekli kalır, değerleri kalmaz. Audit log
  uygulama içinden görülebilir.
- Olumsuz / kabul edilen riskler: Maskeleme tanımlayıcılara dokunmaz (`"jane@x.com"` gibi tırnaklı bir ad ya da veri
  içeren bir tablo/kolon adı kalır). Tüm sayılar maskelendiği için `varchar($1)`, `ORDER BY $1` gibi sorgu şekli
  bilgisi de kaybolur. Clear ve budama sonrası eski sayfalar SQLite'ın silinen rollback journal'ı üzerinden boş disk
  bloklarında kalabilir. Kayıt (maskeleme + SQLite yazımı) async runtime üzerinde senkron çalışır; sonucu değiştirmez,
  sadece çok büyük statement'larda dönüşü geciktirebilir.
  `local`/`dev` tam metin saklar; bu ortamlarda gerçek müşteri verisi varsa o da yerel diske düşer. Frontend'in
  çalıştırmadan engellediği statement'lar geçmişe girmez. Yerel dosya kullanıcı tarafından okunabilir/silinebilir.
- Takip edilmesi gerekenler: kayıtlı ve parametreli sorgular (aynı DB), ortam başına geçmiş ayarı (Settings),
  audit log döndürme ve büyük log'da sondan okuma.
