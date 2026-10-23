# ADR-0012: Bağlantı ve grup dialog'ları

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

ADR-0011 backend'de korumalı bağlantı değişikliklerini ve keychain'i hazırladı; bunları kullanan arayüz yoktu.
Mockup'ta (`docs/design/mockup.html`, `openNewConn` / `openGroupDialog`) dialog tasarımları vardı ama SSH/SSL
sekmeleri ve sahte "Test connection" gibi henüz backend'i olmayan parçalar içeriyordu.

## Karar

1. **Mockup'taki tasarım uygulanır**, backend'i olmayan parçalar çıkarılır: sekmeler şimdilik *General* ve *Safety*;
   SSH / SSL sekmeleri Faz 2'de. Grup dialog'undaki "Default user" ve "Delete group" da şimdilik yok (model ve
   command yok). Statement timeout ayarı yok (read-only oturumlar sabit 300 sn, ADR-0011).
2. **Ortam zorunlu ve önceden seçili değil** (ADR-0004): yeni bağlantıda hiçbir ortam seçili gelmez, seçilmeden
   Save ve Test pasif. Mockup'taki varsayılan `dev` kaldırıldı; yanlışlıkla prod'u `dev` kaydetmek kolay olmasın.
3. **Host adı `prod` / `prd` / `live` içeriyorsa ortam `PROD` yapılır** ve dialog bunu açıkça söyler; kullanıcı
   bilinçli olarak değiştirebilir.
4. **Prod'da read-only anahtarı kilitli ve açık**; diğer ortamlarda opt-in. Kaydedilen `readOnly` alanı prod için
   anlamsız olduğundan `false` yazılır (mod her zaman `env`'den hesaplanır). Prod'dan başka bir ortama geçerken
   anahtar **açık** gelir; kapatmak ayrı bir seçim (ve korumalı değişiklik).
   Host önerisi yalnızca host prod'a benzemeye *başladığında* bir kez çalışır; kullanıcının bilinçli seçimini ezmez.
5. **Korumalı değişiklikte iki adım:** Save, `protectedChanges()` boş değilse önce kırmızı çerçeveli bir onay
   adımı açar: neyin değiştiği listelenir, bağlantının **mevcut adı** yazılmadan kaydedilemez, sonra
   `confirm_connection_change` çağrılır. Kural `src/safety/connection.ts`'de frontend kopyası olarak var; backend
   yine `confirmation_required` dönerse aynı onay adımı açılır (backend otorite).
6. **Bağlantı ve şifre tek çağrıda kaydedilir** (`upsert_connection` / `confirm_connection_change` artık
   `password` alır). Hedef (host, port, kullanıcı, veritabanı) değişip yeni şifre verilmezse eski şifre keychain'den
   **silinir**; yeni şifre yazılamazsa (keychain kilitli) eski şifre yine silinir. Böylece bir hostun şifresi asla
   başka bir hosta gitmez. Kayıt kısmen başarısız olursa dialog workspace'i yeniden okur; arayüz artık doğru
   olmayan ayarları göstermeye devam etmez.
   Şifre alanı kontrolsüz (`ref`), yani DOM'da `value` attribute'u olarak görünmez; store'a yazılmaz. Onay adımına
   geçerken değer okunup sadece dialog state'inde tutulur. Düzenlemede boş şifre = değişmedi.
   Bağlantı adları zorunlu ve (büyük/küçük harf duyarsız) **benzersiz**: onayda yazılan ad tek bir bağlantıyı
   göstermeli. Backend `validate` bunu da kontrol eder.
7. **Test connection gerçek:** yeni `test_connection(connection, password)` command'ı kaydedilmemiş ayarlarla bağlanıp
   kapatır; sonuçta sunucu sürümü, TLS ve mod, read-only ise yetki uyarıları (ADR-0011) gösterilir. Şifre verilmezse
   saklı şifre **yalnızca host, port, kullanıcı ve veritabanı değişmemişse** kullanılır; saklı şifre başka bir hedefe
   gönderilmez.
8. **Dialog altyapısı kendi bileşenimiz** (`src/components/Dialog.tsx`): `role="dialog"`, `aria-modal`, ilk alana
   odak, Tab tuzağı, Esc ile kapanma, kapanınca odak geri döner. ADR-0009'daki "gerekirse Radix" kapısı açık kalıyor.
9. **Boş gruplar** gezginde görünür (yeni grup doldurulabilsin); filtre veya arama aktifken gizlenir.

## Değerlendirilen alternatifler

- **Mockup'taki gibi varsayılan `dev`:** Daha hızlı, ama ADR-0004'ün "ortam seçilmeden kaydedilemez" kuralını
  fiilen boşa çıkarır. Reddedildi.
- **Onayı ayrı bir dialog yerine aynı formda bir alan olarak istemek:** Daha az tık, ama değişikliğin ne olduğu
  görünmez ve alışkanlıkla doldurulur. Reddedildi.
- **Radix UI Dialog:** Erişilebilirlik hazır gelir; ama tek dialog için bağımlılık eklemek ADR-0009'un yönüne ters.

## Sonuçlar

- Olumlu: Bağlantılar artık arayüzden eklenip düzenlenebiliyor; korumalı değişiklik akışı uçtan uca çalışıyor.
- Olumsuz / kabul edilen riskler: Frontend'deki kural backend'in kopyası; ikisi ayrışırsa backend kazanır ama
  kullanıcı bir tık fazla görür. Grup silme ve bağlantı silme henüz yok.
- Takip edilmesi gerekenler: SSH/SSL sekmeleri (Faz 2), silme akışları (prod bağlantısı silmek de onay ister),
  yetki uyarılarının bağlıyken kalıcı gösterimi (SQL konsolu ile).
  **SSH gelince zorunlu:** grubun SSH host'u (ya da bağlantının grubu) değişince prod / read-only bağlantıların
  trafiği ve şifresi başka yere gider. O zaman etkin SSH host'u `same_target`'a girmeli ve prod / read-only bağlantı
  içeren gruplardaki bu değişiklikler de onay istemeli (db-safety-reviewer bulgusu).
