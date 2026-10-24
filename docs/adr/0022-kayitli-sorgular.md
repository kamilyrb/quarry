# ADR-0022: Kayıtlı ve parametreli sorgular

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

Faz 2: "Sorgu geçmişi, kayıtlı ve parametreli sorgular". Geçmiş ADR-0018 ile geldi. Sık kullanılan sorgular
(destek, operasyon düzeltmeleri) isim ve klasörle saklanmalı ve değişen değerler (`user_id`, tarih) her seferinde
elle düzenlenmeden doldurulabilmeli. Parametre doldurma SQL metnini değiştirdiği için güvenlik katmanlarıyla
ilişkisi açık olmalı.

## Karar

1. **Depolama:** ADR-0018'deki `history.db` (SQLite, `0600`) içinde `saved_queries` tablosu (şema sürümü 2). Ad,
   klasör (`/` ile iç içe), açıklama, SQL, tür etiketi, kaydedildiği bağlantı, zamanlar. Ad klasör içinde benzersiz
   (büyük/küçük harf duyarsız). Kayıtlı sorgular kullanıcının bilerek sakladığı içeriktir: **maskelenmez** (geçmişten
   farkı bu); "Clear history" onlara dokunmaz.
2. **Kaydetme:** Konsolda **⌘S** (ya da araç çubuğundaki yer imi düğmesi) seçimi, seçim yoksa tüm editörü kaydeder.
   Kayıtlı bir sorgudan açılmış konsolda kaydetmek onu günceller ("Save as a new query" seçilebilir). Tür etiketi
   (read / write / ddl / mixed) kaydederken sınıflandırıcıdan alınır; **sadece etiket**, çalıştırırken her şey
   yeniden kontrol edilir.
3. **Parametreler:** SQL'de `:ad`. String, tırnaklı tanımlayıcı, yorum ve dollar-quote içindekiler ile `::` cast
   sayılmaz. Değerler **her zaman tırnaklı SQL literal** (`'…'`, `'` iki kez yazılarak) ya da `NULL` olarak yerleşir;
   bir değer statement'ın yapısını değiştiremez (`standard_conforming_strings` her oturumda açık, ADR-0011).
   PostgreSQL tırnaklı literal'i bağlama göre tipe çevirir (`id = '42'`, `LIMIT '10'`). Liste (`IN (:ids)`)
   desteklenmez.
4. **Açma:** Saved rail'inde bir sorguya tıklamak bir dialog açar: bağlantı (ortam etiketiyle, varsayılan:
   kaydedildiği bağlantı ya da aktif bağlantı), parametre değerleri, sonuç SQL'in önizlemesi. "Open in console"
   sonucu **yeni bir konsol sekmesine metin olarak** koyar; **hiçbir şey çalışmaz**. Çalıştırmak normal konsol
   akışıdır (sınıflandırıcı, read-only, riskli statement onayı, prod write unlock). Değişiklik yapan bir sorgu prod
   bağlantıya açılırken dialog kırmızı çerçeveyle uyarır. Konsol `:ad` sözdizimini hiç görmez.
5. Parametreli bir sorgudan açılan konsol kayıtlı sorguya **bağlanmaz**: içinde doldurulmuş değerler vardır, ⌘S
   şablonun üzerine yazmamalı (yeni sorgu olarak kaydeder).

## Değerlendirilen alternatifler

- **Gerçek bind parametreleri (`$1` + ayrı değerler):** En temiz yol; ama çalıştırıcıya (ADR-0011) ve
  sınıflandırıcıya yeni bir yol açar, değerlerin tipleri bilinmez (unknown tipli parametre gerekir), ve geçmiş /
  audit'e ne yazılacağı değişir. Literal yerleştirme mevcut güvenlik yolunu hiç değiştirmez.
- **Konsolda `:ad` çalıştırırken sormak:** Akıcı, ama statement ofsetleri, hata konumları ve onay metni
  yerleştirmeyle kayar; sınıflandırıcı `:ad`'ı ayrıştıramaz. Dialogda doldurmak bunların hepsini önler.
- **Ayrı bir dosya (JSON):** Ekiple paylaşmak kolay; ama arama ve tekil ad kontrolü için yine okunmalı.
  Dışa / içe aktarma ileride eklenebilir.

## Sonuçlar

- Olumlu: Sık sorgular tek tıkla, doğru bağlantıda ve doldurulmuş olarak konsolda; güvenlik yolu aynı kaldı.
- Olumsuz / kabul edilen riskler: Kayıtlı sorgular açık metin saklanır (prod'dan kaydedilen bir sorgunun literal'leri
  dahil); bu kullanıcının bilinçli seçimi. Parametre tipi yok: her şey literal. Dizi dilimi `arr[1:n]` içindeki `:n`
  parametre sanılır. Ekip paylaşımı yok (Faz 5 "dosya olarak paylaşma" ile birlikte düşünülecek).
- Takip edilmesi gerekenler: içe / dışa aktarma, komut paletinden (⌘K) açma, Faz 5 dashboard'larının bu
  sorguları kullanması.
