# ADR-0004: Ortam etiketleri, prod "danger zone" UI'ı ve çok katmanlı read-only koruma

- **Durum:** Kabul edildi (görsel dil bölümü ADR-0008 ile güncellendi)
- **Tarih:** 2026-10-23
- **Karar verenler:** Kamil

## Bağlam

Mevcut araçlarda (DataGrip dahil) en büyük sorunlarımızdan biri: bağlantıyı güvenilir biçimde read-only açmak zor,
ve prod ile dev bağlantısı görsel olarak neredeyse aynı. Yanlış sekmede `UPDATE` çalıştırmak çok kolay.

## Karar

### 1. Her bağlantının zorunlu bir ortam etiketi var

| Ortam     | Renk     | Varsayılan mod | Yazma için gereken            |
|-----------|----------|----------------|-------------------------------|
| `local`   | gri      | read-write     | -                             |
| `dev`     | yeşil    | read-write     | -                             |
| `staging` | turuncu  | read-write     | Riskli sorgularda onay        |
| `prod`    | kırmızı  | **read-only**  | Geçici "write unlock" + onay  |

Bağlantı oluştururken ortam seçilmeden kaydedilemez. Host adı `prod`, `prd`, `live` içeriyorsa `prod` önerilir.

### 2. Prod "danger zone" görsel dili

- Pencerenin tamamında ortam renginde kalın çerçeve; title bar'da ortam rozeti (`PROD · READ-ONLY`).
- Editör ve grid arka planına hafif kırmızı ton; şema ağacında bağlantı ikonu kırmızı.
- Write unlock aktifken çerçeve **çapraz şeritli** olur ve geri sayım gösterilir (varsayılan 10 dk; süre dolunca otomatik read-only).
- Prod'da yazma sorgusu çalıştırmadan önce etkilenecek obje gösterilir ve **veritabanı adını yazarak** onay istenir.
- `DELETE` / `UPDATE` `WHERE` olmadan, `DROP`, `TRUNCATE` her ortamda ekstra uyarı alır.

### 3. Read-only koruma katmanları (defense in depth)

1. **UI katmanı:** Read-only modda grid düzenleme kapalı, "Commit" butonları gizli.
2. **Uygulama katmanı (Rust):** Her statement çalıştırılmadan önce parse edilip sınıflandırılır
   (`read` / `write` / `ddl` / `tx-control` / `session`). Read-only modda `read` dışındaki her şey reddedilir.
   `SET`, `RESET`, `SET TRANSACTION`, `BEGIN`, `COMMIT`, `DO`, `CALL`, `COPY ... FROM` de reddedilir.
   Parse edilemeyen statement **reddedilir** (fail closed).
3. **PostgreSQL katmanı:** Read-only bağlantılarda oturum `default_transaction_read_only = on` ile açılır
   ve her sorgu `BEGIN READ ONLY ... ROLLBACK` içinde çalıştırılır. Sorgular tek statement olarak
   (extended protocol) gönderilir, böylece araya `SET` sıkıştırılamaz.
4. **Önerilen (opsiyonel) 4. katman:** Bağlantı ayarlarında, prod için DB tarafında sadece `SELECT` yetkisi olan
   bir rol kullanılması önerilir; UI bunu "en güvenli" seçenek olarak gösterir.

Bilinen sınır: Read-only transaction içinde bile yan etkisi olan fonksiyonlar (ör. `dblink`) teorik olarak dışarı yazabilir.
Bu yüzden 4. katman (DB rolü) prod için tavsiye edilir.

## Değerlendirilen alternatifler

- **Sadece `default_transaction_read_only`:** Kullanıcı `SET default_transaction_read_only = off` ile kapatabilir. Tek başına yetersiz.
- **Sadece uygulama tarafında SQL kontrolü:** Parser hatası = güvenlik açığı. Tek başına yetersiz.
- **Sadece UI uyarısı:** Uyarı körlüğü oluşur.

## Sonuçlar

- Olumlu: Prod'da kaza yapmak birden fazla bilinçli adım gerektirir; kullanıcı her an hangi ortamda olduğunu görür.
- Olumsuz: Prod'da meşru yazma işlemleri biraz daha yavaş. Bu bilinçli bir tercih.
- Takip: SQL sınıflandırıcı için kapsamlı test seti (bypass denemeleri dahil) yazılmalı. Görsel dil `docs/design/` altında.
