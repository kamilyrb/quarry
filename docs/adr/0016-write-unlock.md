# ADR-0016: Prod'da write unlock ve audit log

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

ADR-0004: prod bağlantılar read-only açılır; yazma "geçici ve açık bir kullanıcı eylemiyle" verilir, süre dolunca
otomatik read-only'ye dönülür, her yazma veritabanı adı yazılarak onaylanır. Şimdiye kadar unlock sadece arayüzdeki
bir buton ve frontend durumuydu; backend prod'da hiçbir yazmaya izin vermiyordu. Bu ADR unlock'ın backend kurallarını,
onay akışını ve audit log'u belirler.

## Karar

1. **Unlock backend durumudur**, frontend durumu değil. `unlock_writes(connection, minutes, reason, confirmation)`:
   - Sadece **prod** oturumunda (opt-in read-only diğer ortamlarda değil; orada read-only bağlantı ayarından kapatılır).
   - Süre **5 / 10 / 30 dk** (varsayılan 10); başka değer reddedilir.
   - **Gerekçe zorunlu** (boş olamaz) ve `confirmation` veritabanı adına eşit olmalı.
   - Bitiş zamanı backend'de tutulur, her statement'ta kontrol edilir; **hem monoton saat hem duvar saati** geçmiş
     olmamalı (monoton saat bilgisayar uykudayken ilerlemez; uyanınca süre dolmuş sayılır). Süre dolunca hiçbir şey
     yapmadan read-only'dir; ayrıca birkaç saniyede bir bakan bir zamanlayıcı audit'e `expired` yazar. `lock_writes` erken kapatır. Bağlantı düzenlenince
     ya da oturum kapanınca unlock da gider (oturumla birlikte).
2. **Unlock açıkken ne değişir:**
   - **Okumalar değişmez**: yine `READ ONLY` transaction, volatile kontrolü, satır limiti (ADR-0011).
   - **`write` ve `ddl`** statement'ları çalışabilir; her biri **kendi** `BEGIN READ WRITE … COMMIT` transaction'ında,
     `statement_timeout = 300s`, `lock_timeout = 5s` ve doğrulanmış `standard_conforming_strings` ile. Hata olursa
     `ROLLBACK`; durum bilinmiyorsa oturum kapatılır (ADR-0011 kuralı). Advisory lock kontrolü sürer.
   - **`tx-control` ve `session`** (`BEGIN`, `COMMIT`, `SET`, `DO`, `CALL` dışındaki oturum komutları…) **yine engelli**:
     açık kalan transaction, unutulan kilit veya oturum ayarı değiştirme riski yok. Çok adımlı işler için tek statement
     (CTE) ya da prod dışı ortam.
   - **Her yazma onay ister:** frontend statement'ı ve risk bayraklarını gösterir, kullanıcı veritabanı adını yazar;
     backend de `confirmation == database` kontrol eder (UI hatası tek başına yazdıramaz).
   - **Her yazmadan sonra bağlantı yenilenir** (db-safety-reviewer). "Yazma" sınıfındaki bir statement oturumu da
     değiştirebilir: `SELECT set_config('default_transaction_read_only','off',false)`, `DO $$ … SET … $$`,
     `DO` içinden `PREPARE` / `LISTEN` / `DECLARE … WITH HOLD`, oturum advisory lock'u. Doğrudan `SET`, `RESET`,
     `PREPARE` engelli ama bu yollar değil. Bu yüzden yazma (başarılı ya da değil) bittiğinde ana bağlantı kapatılır ve
     normal read-only kurulumla yenisi açılır; hiçbir oturum durumu (ayar, `search_path`, rol, prepared statement,
     cursor, LISTEN, advisory lock, temp nesne) o statement'tan sonraya kalmaz. Prod'da yazma nadir ve elle
     onaylandığı için yeniden bağlanma maliyeti kabul edildi. Yeniden bağlanılamazsa oturum kapalıdır (fail closed).
   - **COPY … FROM STDIN / TO STDOUT** konsolda desteklenmez ve baştan reddedilir (COPY alt protokolü yok).
   - Etkilenen satır sayısı yazmalarda **gerçek** sayıdır (satır limitinin ötesi de sayılır); `EXPLAIN ANALYZE`'da
     bilinmez olarak raporlanır. COMMIT sırasında bağlantı koparsa sonuç `unknown` olarak raporlanır ve audit'e yazılır.
3. **Audit log:** uygulama veri klasöründe **sadece eklenen JSONL** dosyası (`audit.log`), her satır bir olay:
   `unlock` (gerekçe, süre), `lock`, `expired`, `write` (statement metni, sınıf), `write-result` (`committed` /
   `failed` / `unknown`, etkilenen satır, hata). Bağlantı adı, ortam, host, veritabanı ve kullanıcı her olayda,
   **oturumun açıldığı andaki** bağlantı bilgisinden yazılır; şifre asla. Unlock açıkken oturum kapanırsa (bağlantı
   düzenleme, disconnect) `lock` yazılır; düzenlemede oturum, yeni ayarlar kaydedilmeden **önce** kapatılır.
   Şifre taşıyabilecek statement'lar (`CREATE/ALTER ROLE … PASSWORD`, user mapping, foreign server, subscription)
   literal'leri maskelenerek (`pg_query::normalize`) yazılır; `DO` gövdesindeki gizli bilgiler görülemez. Dosya `0600`
   izinle oluşturulur.
   **Fail closed:** yazma öncesi `write` niyeti log'a yazılamazsa statement çalıştırılmaz; unlock log'a yazılamazsa
   unlock verilmez. Yazma sonrası sonucu loglamak başarısız olursa yazma geri alınamaz; hata stderr'e yazılır.
4. Arayüz: danger strip'teki "Unlock writes…" dialog'u (gerekçe, süre, ad yazma; mockup `openUnlock`), açıkken şerit
   çapraz desenli ve geri sayımlı (ADR-0008), "Lock now". Konsolda mod çipi geri sayımı gösterir; prod'daki her yazma
   kırmızı onay dialog'u açar (mockup `confirmWrite`; etkilenecek satır tahmini Faz 2).
5. İleride (imzalı sürümle): unlock'ta Touch ID / Windows Hello (roadmap, Faz 2).

## Değerlendirilen alternatifler

- **Unlock'ı frontend'de tutmak:** UI hatası ya da kötü niyetli bir çağrı prod'a yazdırabilirdi. Reddedildi.
- **Unlock'ta oturumu read-write'a çevirmek (`SET default_transaction_read_only = off`):** Okumalar da korumasız kalır,
  süre dolunca ayarı geri almak bir yarış olur. Her yazmayı ayrı transaction'da açıkça `READ WRITE` başlatmak daha net.
- **Manuel transaction'a izin vermek:** Birden fazla statement'ı birlikte commit etmek mümkün olurdu; ama süre dolunca
  açık transaction'ın ne olacağı ve kilitler ek kurallar ister. Şimdilik hayır (Kamil).
- **SQLite audit / hedef veritabanında audit tablosu:** Sorgulanabilir ya da ekibe görünür; ama ek bağımlılık ya da
  prod'da şema ve yetki gerektirir. Önce yerel JSONL.

## Sonuçlar

- Olumlu: Prod'a yazma üç bilinçli adım ister (unlock + gerekçe + ad; her yazmada ad), backend her adımı kendisi doğrular,
  her şey audit'e düşer, süre dolunca kendiliğinden kapanır.
- Olumsuz / kabul edilen riskler: Audit log yerel ve kullanıcı tarafından silinebilir (kurcalamaya dayanıklı değil);
  ekip görünürlüğü yok. Çok adımlı transaction prod'da yapılamaz. Backend onayı bir insanın yazdığını kanıtlayamaz.
- Takip edilmesi gerekenler: audit görüntüleyici, log döndürme, EXPLAIN ile etkilenecek satır tahmini, Touch ID.
