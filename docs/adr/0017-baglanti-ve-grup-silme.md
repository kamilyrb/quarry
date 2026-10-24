# ADR-0017: Bağlantı ve grup silme

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

Bağlantılar ve gruplar eklenip düzenlenebiliyordu ama silinemiyordu. Silme de bir korumalı değişiklik: prod bir
bağlantıyı yanlışlıkla silmek, açık bir oturumu ve keychain'deki şifreyi sahipsiz bırakmak olmamalı. ADR-0011 ve
ADR-0016 silme için iki takip bırakmıştı (keychain kaydı silinmeli; unlock açıksa `lock` yazılmalı).

## Karar

1. **Bağlantı silme** (`delete_connection(connection, confirmation)`):
   - Prod ya da read-only bağlantı **adı yazılmadan** silinemez (korumalı değişikliklerle aynı kural, ADR-0011 §3).
     Diğerleri tek onayla silinir.
   - Sıra: onay kontrolü ve bağlantının workspace'ten silinmesi (reddedilirse hiçbir şeye dokunulmaz) → oturum kapatılır
     ve unlock açıksa audit'e **hemen** `lock` yazılır → keychain kaydı silinir (bellek önbelleği de). Önce silmek, aynı
     anda başlayan bir `connect`'in silinmiş bağlantıya oturum açmasını önler. Keychain hatası (ör. reddedilen izin)
     silmeyi geri almaz; uyarı olarak loglanır, kayıt kimsenin yeniden kullanmayacağı rastgele bir id altında kalır.
     Arayüz bir hata görürse workspace'i yeniden okur; bağlantı gitmişse başarıdaki gibi temizler (db-safety-reviewer).
   - Arayüz o bağlantının sekmelerini, oturum, şema, unlock ve sonuç durumunu temizler; dialog kaç sekmenin kapanacağını
     ve audit log'un korunduğunu söyler.
2. **Grup silme** (`delete_group(group)`): sadece **boş** gruplar (alt grubu ve bağlantısı yok). Dolu bir grubu silmek,
   içindeki prod bağlantılarını sessizce silmek demek olurdu; arayüz butonu kapalı gösterip nedenini söyler.
3. Audit log silme sırasında değişmez; silinen bağlantının geçmiş kayıtları kalır.

## Değerlendirilen alternatifler

- **Grubu içindekilerle birlikte silmek:** Hızlı ama tek tıkla birden çok prod bağlantısı gidebilir. Reddedildi.
- **Grubu silince içindekileri üst gruba taşımak:** Mantıklı bir sonraki adım; ama sessiz taşıma, bağlantının görünen
  yolunu (ADR-0007) değiştirir. Şimdilik açıkça taşıma (bağlantı düzenleme) gerekiyor.
- **"Geri alınabilir" silme (çöp kutusu):** Workspace küçük, bağlantı yeniden eklenebilir; şimdilik gerek görülmedi.

## Sonuçlar

- Olumlu: Prod bağlantısı yanlışlıkla silinemez; silme şifre ya da açık oturum bırakmaz.
- Olumsuz: Dolu grubu silmek için önce içini boşaltmak gerekir.
- Takip edilmesi gerekenler: gruplar arası sürükle-bırak taşıma; çoklu seçimle silme.
